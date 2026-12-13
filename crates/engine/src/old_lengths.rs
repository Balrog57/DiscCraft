//! Projects from before M6.827, when the last one to three pictures of an MP4 file that holds them back (B pictures, and
//! no edit list) were not counted: its clips are that much longer now, and what is behind one on its timeline, the
//! chapters, the sound, the subtitles and the other clips, would no longer be where the project's author put it. Such a
//! clip gets the out point it had.
//!
//! And projects from before M6.859, when a clip of an AVI or an Ogg file went on for as long as the file's sound, its last
//! picture held: such a clip ends with its picture now, and what is behind it moves up to it.

use std::collections::BTreeMap;

use disccraft_project::{Asset, AssetId, ClipTrim, Project, TimelineId};

use crate::Session;

/// Gives each clip of `project`, when it is from before M6.827, the out point that keeps what is behind it in its
/// place. The last clip of a track has nothing behind it and plays to the last picture of its file.
pub(crate) fn keep(project: &mut Project) {
    if std::mem::replace(&mut project.counts_last_pictures, true) {
        return;
    }
    let rate = project.settings.frame_rate().as_f64();
    let (assets, mut ends) = (&project.assets, BTreeMap::new());
    let mut end_of = |asset: AssetId| {
        *ends
            .entry(asset)
            .or_insert_with(|| assets.get(&asset).and_then(|asset| end_before(asset, rate)))
    };
    for timeline in project.timelines.values_mut() {
        let videos = timeline.videos();
        let behind = videos.len().saturating_sub(1);
        for (clip, video) in videos.into_iter().enumerate().take(behind) {
            let trim = timeline.video_trim(clip);
            if trim.end.is_some() {
                continue;
            }
            let Some(end) = end_of(video).filter(|end| *end > trim.start) else {
                continue;
            };
            if timeline.video_trims.len() <= clip {
                timeline
                    .video_trims
                    .resize(clip.saturating_add(1), ClipTrim::default());
            }
            if let Some(slot) = timeline.video_trims.get_mut(clip) {
                slot.end = Some(end);
            }
        }
        for track in &mut timeline.audio {
            let clips = track.clips();
            let behind = clips.len().saturating_sub(1);
            for (number, mut clip) in clips.into_iter().take(behind) {
                if clip.trim_end.is_none()
                    && let Some(end) = end_of(clip.asset).filter(|end| *end > clip.trim_start)
                {
                    clip.trim_end = Some(end);
                    let _ = track.set_clip(number, clip);
                }
            }
        }
    }
}

/// The frames `asset`'s file was taken to play, `rate` a second, when it is one whose last pictures were not counted.
fn end_before(asset: &Asset, rate: f64) -> Option<u32> {
    let seconds = disccraft_transcode::seconds_without_the_last_pictures(&asset.media_file())?;
    // `as` saturates; a clip's length is far inside the range.
    Some((seconds * rate).round() as u32).filter(|frames| *frames > 0)
}

/// Moves up what is behind the clips of `session`'s project, when it is from before M6.859, whose files' sound runs on
/// after their picture.
pub(crate) fn end_with_pictures(session: &mut Session) {
    if std::mem::replace(&mut session.project.ends_with_pictures, true) {
        return;
    }
    let rate = session.project.settings.frame_rate().as_f64();
    let mut lengths = BTreeMap::new();
    let mut held: Vec<(TimelineId, Vec<i64>)> = Vec::new();
    for (id, timeline) in &session.project.timelines {
        let clips = timeline.videos().into_iter().enumerate();
        let longer = clips.map(|(clip, video)| {
            let lengths = *lengths.entry(video).or_insert_with(|| {
                let file = session.project.assets.get(&video)?.media_file();
                let before = disccraft_transcode::seconds_with_the_sound_after(&file)?;
                let now = disccraft_transcode::probe_seconds(&file).ok()?;
                // `as` saturates; a clip's length is far inside the range.
                Some([before, now].map(|seconds| (seconds * rate).round() as i64))
            });
            let trim = timeline.video_trim(clip);
            let [before, now] = lengths.map_or([0, 0], |ends| {
                ends.map(|end| trim.end.map_or(end, |trim| end.min(i64::from(trim))))
            });
            before.saturating_sub(now).max(0)
        });
        let longer: Vec<i64> = longer.collect();
        if longer.iter().any(|held| *held > 0) {
            held.push((*id, longer));
        }
    }
    for (timeline, held) in held {
        // A timeline with a file that cannot be read stays as it is.
        let _ = crate::commands::close_up(session, timeline, &held);
    }
}
