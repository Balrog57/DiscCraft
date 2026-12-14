//! `timeline.importSourceSubtitles`: the subtitle tracks inside the video files of a timeline's clips as its subtitle
//! tracks (M6.422 for the first clip, M6.832 for all of them).
//!
//! A subtitle track is one file. When the clips' own come from several files, they are written as one after another
//! into a file of the track's own, each whole, and the track's stretches ([`SubtitleSpan`]) say what each clip shows
//! of it: the same the track keeps when its clips are edited (M6.820), so a trim can be taken back, and the subtitles
//! move, go and come back with their clips as the sound does. A project holds nothing new for it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use disccraft_dvd::PicturePart;
use disccraft_menu::subtitle_file::{read_subtitles, write_srt};
use disccraft_project::{AssetKind, SubtitleSpan, SubtitleTrack, Tick, TimelineId};
use disccraft_transcode::{EmbeddedFormat, EmbeddedSubtitle};
use serde_json::Value;

use super::object;
use super::timeline::{ClipPlace, MAX_SUBTITLE_TRACKS, clip_places, file_frames};
use crate::params::req_u64;
use crate::{CommandResult, Session};

/// Ticks in a millisecond.
const MS: i64 = 254_016_000;

/// M6.1041: a subtitle track inside a video that the timeline did not get: it was left out, and nothing was said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LeftOutSubtitle {
    /// What it is: `text`, `PGS`, `VobSub`, or (those that are not read) `DVB`, `ARIB`, `teletext`, ...
    format: String,
    /// The language the file names for it: as a track holds it (`de`), or as written when it is none of those.
    language: Option<String>,
    why: Why,
}

/// Why a subtitle track was left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    /// Its format is not read.
    Format,
    /// It is empty or damaged, or could not be written.
    Nothing,
    /// The timeline has as many as a disc takes.
    Full,
}

impl LeftOutSubtitle {
    /// The track `subtitle`, which could have been taken out.
    pub(super) fn new(subtitle: &EmbeddedSubtitle, why: Why) -> Self {
        Self {
            format: name_of(subtitle.format).to_owned(),
            language: subtitle.language.as_deref().map(code_of),
            why,
        }
    }

    /// The tracks of the video file at `path` of a format that is not read.
    pub(super) fn of_file(path: &Path) -> impl Iterator<Item = Self> {
        let tracks = disccraft_transcode::unusable_subtitles(path).into_iter();
        tracks.map(|track| Self {
            format: track.format,
            language: track.language.as_deref().map(code_of),
            why: Why::Format,
        })
    }

    /// A command's field that says `tracks`.
    pub(super) fn field(tracks: &[Self]) -> (&'static str, Value) {
        let tracks = tracks.iter().map(|track| {
            let why = match track.why {
                Why::Format => "format",
                Why::Nothing => "nothing",
                Why::Full => "full",
            };
            object(&[
                ("format", Value::from(track.format.as_str())),
                ("language", Value::from(track.language.as_deref())),
                ("why", Value::from(why)),
            ])
        });
        ("subtitlesLeftOut", tracks.collect())
    }
}

/// A language as a track holds it, when it is one of those.
fn code_of(written: &str) -> String {
    disccraft_bdmv::iso639_1(written)
        .unwrap_or(written)
        .to_owned()
}

/// What a subtitle track of this format is called in a command's answer.
fn name_of(format: EmbeddedFormat) -> &'static str {
    match format {
        EmbeddedFormat::Text => "text",
        EmbeddedFormat::Pgs => "PGS",
        EmbeddedFormat::VobSub => "VobSub",
    }
}

/// A subtitle track inside the files of some of the clips: the same language in each.
struct Found {
    format: EmbeddedFormat,
    forced: bool,
    language: Option<&'static str>,
    /// The clips that have it (by their place on the timeline), and the number of its stream in each one's file.
    clips: Vec<(usize, usize)>,
}

/// A file's subtitles as a track shows them: one clip, or several that play one part of the video after another.
struct Copy {
    file: PathBuf,
    clips: Vec<usize>,
}

/// M6.832: the subtitle tracks inside the video files of all of the timeline's clips (before, the first one's only).
/// Those the timeline has already are not added again (M6.871).
pub(super) fn run_import_source_subtitles(session: &mut Session, params: &Value) -> CommandResult {
    let timeline = TimelineId(req_u64(params, "timeline")?);
    let places = clip_places(session, timeline)?;
    let files: Vec<Option<PathBuf>> = places
        .iter()
        .map(|place| {
            let asset = session.project.assets.get(&place.asset)?;
            (asset.kind == AssetKind::Video).then(|| asset.media_file().into_owned())
        })
        .collect();
    if files.iter().all(Option::is_none) {
        return Err(format!("timeline {} has no video file", timeline.0));
    }
    let found = tracks_of(&files);
    // As an asset's path is written, to know a track's file again.
    let folder = session.subtitle_folder();
    let mut taken = TakenOut {
        folder: std::path::absolute(&folder).unwrap_or(folder),
        files: BTreeMap::new(),
    };
    let english = |track: &Found| track.language.is_none_or(|language| language == "en");
    // English on every track counts as the files saying nothing, as for the sound streams.
    let all_english = found.iter().all(english);
    let (mut added, mut extended, mut there, mut skipped) = (0usize, 0usize, 0usize, 0usize);
    let mut used: Vec<usize> = Vec::new();
    let videos: BTreeSet<&Path> = files.iter().flatten().map(PathBuf::as_path).collect();
    let mut left_out: Vec<LeftOutSubtitle> = videos
        .into_iter()
        .flat_map(LeftOutSubtitle::of_file)
        .collect();
    let of_track = |track: &Found, why| LeftOutSubtitle {
        format: name_of(track.format).to_owned(),
        language: track.language.map(str::to_owned),
        why,
    };
    for track in &found {
        let Some((asset, spans, parts)) =
            lay_out(session, timeline, (&places, &files), track, &mut taken)
        else {
            left_out.push(of_track(track, Why::Nothing));
            skipped += 1;
            continue;
        };
        let language = track.language.filter(|_| !all_english).unwrap_or_default();
        let Some(tracks) = session.project.timeline(timeline).map(|at| &at.subtitles) else {
            break;
        };
        // The file of each track that still shows it as it is (one whose subtitles were edited does not).
        let shown: Vec<Option<&Path>> = tracks
            .iter()
            .enumerate()
            .map(|(number, old)| {
                let old = session.project.assets.get(&old.asset)?;
                (!used.contains(&number) && old.cues.is_none()).then(|| Path::new(&old.path))
            })
            .collect();
        // M6.871: a track with these very subtitles stays the one it is, with what the clips show of them now.
        let same = shown.iter().position(|old| *old == Some(asset.as_path()));
        // A track that shows some of the same, taken out when there were fewer clips, takes them all. M6.1058: so does one
        // with what the video had before it was exported once more, when nobody has edited it.
        let shows = |is_it: fn(&Path, &Path) -> bool| {
            let mut shown = shown.iter();
            shown.position(|old| old.is_some_and(|old| parts.iter().any(|part| is_it(old, part))))
        };
        let before = shows(is_of).or_else(|| shows(disccraft_transcode::are_of_one_track));
        if let Some(number) = same {
            let old = session
                .project
                .timelines
                .get_mut(&timeline)
                .and_then(|at| at.subtitles.get_mut(number));
            if let Some(old) = old {
                let mut before = old.spans.clone();
                old.set_stretches(spans);
                // One that ran to the end of its file ends with its clip now: nothing to tell.
                if let (Some(last), Some(now)) = (before.last_mut(), old.spans.last())
                    && last.end.is_none()
                {
                    last.end = now.end;
                }
                let whole_before = before.is_empty()
                    && matches!(old.spans.as_slice(), [only] if only.start.0 == 0 && only.offset.0 == 0);
                if before == old.spans || whole_before {
                    there += 1;
                } else {
                    extended += 1;
                }
                if old.language.is_empty() {
                    old.language = language.to_owned();
                }
            }
            used.push(number);
            continue;
        }
        if before.is_none() && tracks.len() >= MAX_SUBTITLE_TRACKS {
            left_out.push(of_track(track, Why::Full));
            skipped += 1;
            continue;
        }
        let count = tracks.len();
        let Ok(asset) = session.project.add_asset(&asset) else {
            left_out.push(of_track(track, Why::Nothing));
            skipped += 1;
            continue;
        };
        let Some(tracks) = session
            .project
            .timelines
            .get_mut(&timeline)
            .map(|at| &mut at.subtitles)
        else {
            break;
        };
        if let Some((number, old)) = before.and_then(|at| Some((at, tracks.get_mut(at)?))) {
            (old.asset, old.stream) = (asset, 0);
            old.set_stretches(spans);
            // With the other files it is known which of the languages it is.
            if old.language.is_empty() {
                old.language = language.to_owned();
            }
            used.push(number);
            extended += 1;
        } else {
            let mut track = SubtitleTrack {
                stream: 0,
                asset,
                language: language.to_owned(),
                group: 0,
                spans: Vec::new(),
            };
            track.set_stretches(spans);
            tracks.push(track);
            used.push(count);
            added += 1;
        }
    }
    let mut answer = vec![
        ("added", Value::from(added)),
        ("extended", Value::from(extended)),
        ("there", Value::from(there)),
        ("skipped", Value::from(skipped)),
    ];
    if !left_out.is_empty() {
        answer.push(LeftOutSubtitle::field(&left_out));
    }
    Ok(object(&answer))
}

/// The subtitle tracks inside the clips' `files`. A clip's go to the tracks of the clips before it that have their
/// format and language, then to those of which either file names no language, in the files' order; the others are
/// tracks of their own.
fn tracks_of(files: &[Option<PathBuf>]) -> Vec<Found> {
    let mut known: BTreeMap<&Path, Vec<EmbeddedSubtitle>> = BTreeMap::new();
    let mut tracks: Vec<Found> = Vec::new();
    for (clip, file) in files.iter().enumerate() {
        let Some(file) = file.as_deref() else {
            continue;
        };
        let inside = known
            .entry(file)
            .or_insert_with(|| disccraft_transcode::embedded_subtitles(file));
        let language = |one: &EmbeddedSubtitle| {
            let code = one.language.as_deref()?;
            disccraft_bdmv::iso639_1(code)
        };
        let mut left: Vec<&EmbeddedSubtitle> = inside.iter().collect();
        for named in [true, false] {
            left.retain(|one| {
                let place = tracks.iter_mut().find(|track| {
                    track.format == one.format
                        && track.forced == one.forced
                        && track.clips.iter().all(|(other, _)| *other != clip)
                        && if named {
                            track.language == language(one)
                        } else {
                            track.language.is_none() || language(one).is_none()
                        }
                });
                let Some(track) = place else {
                    return true;
                };
                track.clips.push((clip, one.stream));
                track.language = track.language.or(language(one));
                false
            });
        }
        tracks.extend(left.into_iter().map(|one| Found {
            format: one.format,
            forced: one.forced,
            language: language(one),
            clips: vec![(clip, one.stream)],
        }));
    }
    tracks
}

/// The subtitles taken out of the video files, each once.
struct TakenOut {
    folder: PathBuf,
    files: BTreeMap<(PathBuf, usize), Option<PathBuf>>,
}

impl TakenOut {
    fn file(&mut self, video: &Path, stream: usize) -> Option<PathBuf> {
        let folder = &self.folder;
        self.files
            .entry((video.to_path_buf(), stream))
            .or_insert_with(|| {
                disccraft_transcode::extract_embedded_subtitle(video, stream, folder).ok()
            })
            .clone()
    }
}

/// The file of `track`, what the timeline's clips show of it and the files it was put together from. `None` when
/// nothing of it can be taken out.
fn lay_out(
    session: &mut Session,
    timeline: TimelineId,
    (places, files): (&[ClipPlace], &[Option<PathBuf>]),
    track: &Found,
    taken: &mut TakenOut,
) -> Option<(PathBuf, Vec<SubtitleSpan>, Vec<PathBuf>)> {
    let mut copies: Vec<Copy> = Vec::new();
    for (clip, stream) in &track.clips {
        let Some(file) = files
            .get(*clip)
            .and_then(Option::as_deref)
            .and_then(|video| taken.file(video, *stream))
        else {
            continue;
        };
        // A clip that goes on in the same file after the one before shares its copy: a film cut into many clips stays
        // one file.
        let goes_on = copies.last().is_some_and(|last| {
            last.file == file
                && last
                    .clips
                    .last()
                    .and_then(|before| places.get(*before))
                    .zip(places.get(*clip))
                    .is_some_and(|(before, now)| end_of(before) <= i64::from(now.trim_start))
        });
        match copies.last_mut() {
            Some(last) if goes_on => last.clips.push(*clip),
            _ => copies.push(Copy {
                file,
                clips: vec![*clip],
            }),
        }
    }
    for copy in &copies {
        session.made_file(&copy.file);
    }
    let rate = session.project.settings.frame_rate();
    let whole = places.len() == 1
        && session
            .project
            .timeline(timeline)
            .is_some_and(|found| found.video_trim(0).end.is_none());
    // Where each copy starts in the track's file, and how long it is.
    let mut starts: Vec<(Tick, Tick)> = Vec::new();
    let mut spans = Vec::new();
    let mut base = 0i64;
    for copy in &copies {
        let first = places.get(*copy.clips.first()?)?;
        let video = files.get(*copy.clips.first()?)?.clone()?;
        let frames = file_frames(session, first.asset, &video).ok()?;
        // Whole milliseconds, as a subtitle file's times are.
        let length = rate
            .tick_of(frames)
            .0
            .max(0)
            .checked_add(MS - 1)?
            .div_euclid(MS)
            .checked_mul(MS)?;
        for clip in &copy.clips {
            let place = places.get(*clip)?;
            let start = base.checked_add(rate.tick_of(i64::from(place.trim_start)).0)?;
            let end = base.checked_add(rate.tick_of(end_of(place)).0)?;
            spans.push(SubtitleSpan {
                start: Tick(start),
                // All of a lone clip's file (nothing to say when it starts with the timeline).
                end: (!whole).then_some(Tick(end)),
                offset: Tick(rate.tick_of(place.start).0.checked_sub(start)?),
            });
        }
        starts.push((Tick(base), Tick(length)));
        base = base.checked_add(length)?;
    }
    let parts: Vec<PathBuf> = copies.into_iter().map(|copy| copy.file).collect();
    let file = match parts.as_slice() {
        [] => return None,
        [one] => one.clone(),
        [first, ..] => {
            let file = joined(session, track.format, &parts, &starts)?;
            disccraft_transcode::taken_out_too(first, &file);
            session.made_file(&file);
            file
        }
    };
    Some((file, spans, parts))
}

/// The frame of its file that a clip ends before.
fn end_of(place: &ClipPlace) -> i64 {
    i64::from(place.trim_start).saturating_add(place.frames)
}

/// What the name of a file joined of several ends in, before its number.
const JOINED: &str = ".clips";

/// Whether the subtitle file `path` is `part` or a file that was joined starting with it.
fn is_of(path: &Path, part: &Path) -> bool {
    let name = |path: &Path| {
        let stem = path.file_stem()?.to_str()?.to_owned();
        Some((path.parent()?.to_path_buf(), stem))
    };
    path == part
        || name(path)
            .zip(name(part))
            .is_some_and(|((folder, name), (own, part))| {
                folder == own
                    && name
                        .strip_prefix(&part)
                        .is_some_and(|rest| rest.starts_with(JOINED))
            })
}

/// Writes the subtitles of the files `parts`, each from its place in `starts` on, as one file beside the first. A file
/// there with other subtitles stays (another timeline's, or what an undo comes back to): the new one is numbered.
fn joined(
    session: &Session,
    format: EmbeddedFormat,
    parts: &[PathBuf],
    starts: &[(Tick, Tick)],
) -> Option<PathBuf> {
    let first = parts.first()?;
    let stem = first.file_stem()?.to_str()?;
    // WebVTT and the other texts are all written as SRT.
    let extension = match format {
        EmbeddedFormat::Text => "srt",
        EmbeddedFormat::Pgs => "sup",
        EmbeddedFormat::VobSub => "idx",
    };
    let new = first.with_file_name(format!("{stem}{JOINED}.new.{extension}"));
    let written =
        match format {
            EmbeddedFormat::Text => {
                let mut cues = Vec::new();
                for (part, (start, length)) in parts.iter().zip(starts) {
                    let own = read_subtitles(part, &session.project.settings).ok()?;
                    cues.extend(own.into_iter().filter(|cue| cue.start < *length).map(
                        |mut cue| {
                            cue.end = Tick(cue.end.min(*length).0.saturating_add(start.0));
                            cue.start = Tick(cue.start.0.saturating_add(start.0));
                            cue
                        },
                    ));
                }
                std::fs::write(&new, write_srt(&cues)).is_ok()
                    && read_subtitles(&new, &session.project.settings).is_ok()
            }
            EmbeddedFormat::Pgs | EmbeddedFormat::VobSub => {
                let parts: Vec<PicturePart<'_>> = parts
                    .iter()
                    .zip(starts)
                    .map(|(file, (start, length))| PicturePart {
                        file,
                        start: *start,
                        length: *length,
                    })
                    .collect();
                disccraft_dvd::join_pictures(&parts, &new).is_ok()
            }
        };
    // A VobSub's second file goes with the first.
    let files = |path: &Path| -> Vec<PathBuf> {
        let sub = (format == EmbeddedFormat::VobSub).then(|| path.with_extension("sub"));
        [Some(path.to_path_buf()), sub]
            .into_iter()
            .flatten()
            .collect()
    };
    let discard = || {
        for file in files(&new) {
            let _ = std::fs::remove_file(file);
        }
    };
    if !written {
        discard();
        return None;
    }
    let same = |other: &Path| {
        files(&new).iter().zip(files(other)).all(|(new, old)| {
            std::fs::read(new)
                .ok()
                .zip(std::fs::read(old).ok())
                .is_some_and(|(new, old)| new == old)
        })
    };
    for number in 1..=999u32 {
        let number = if number == 1 {
            String::new()
        } else {
            format!("-{number}")
        };
        let path = first.with_file_name(format!("{stem}{JOINED}{number}.{extension}"));
        if same(&path) {
            discard();
            return Some(path);
        }
        if files(&path).iter().any(|file| file.exists()) {
            continue;
        }
        for (new, file) in files(&new).iter().zip(files(&path)) {
            std::fs::rename(new, file).ok()?;
        }
        return Some(path);
    }
    discard();
    None
}
