//! M6.829: the sound, the chapters and the subtitles of an HD title where its pictures are.
//!
//! A timeline counts frames of the disc's standard, an HD title its own pictures: five frames of 29.97 a second are four
//! pictures of 23.976. A clip that is encoded gets as many pictures as end nearest its end on the timeline (M6.810), but
//! one that goes on the disc as it is has the pictures it has, up to half a frame more or less than the timeline counts
//! for it. Each such clip moved the ones after it by that much from their sound: a timeline of sixty of them was up to a
//! second off at its end. No picture can be left out of such a clip, or shown twice, without encoding it, so what goes
//! with the pictures is moved to them instead: each clip's sound to the frame nearest its first picture, chapters and
//! subtitles to its very time.

use disccraft_dvd::SubtitleTrack;
use disccraft_project::{AudioClip, Project, Timeline};

/// Ticks a second of the times on a disc (27 MHz).
const CLOCK: i128 = 27_000_000;
/// How far (27 MHz) a title's clips may be from their places on the timeline: 25 milliseconds. That is more than half a
/// picture of 23.976 a second, what clips that are encoded are at most: such titles stay as they were.
const NEAR: i64 = 675_000;

/// Where the clips of a title start, on its timeline and on the disc (27 MHz from the title's start), for a title whose
/// pictures are not where the timeline has them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Places {
    /// Each clip's start on the timeline and on the disc, in order.
    starts: Vec<(i64, i64)>,
    /// The disc standard's frames a second (numerator, denominator): what the timeline counts.
    standard: (u32, u32),
}

/// The time (27 MHz) of number `count` of what comes `num / den` times a second.
fn time_of(count: u64, (num, den): (u32, u32)) -> Option<i64> {
    let time = i128::from(count) * i128::from(den) * CLOCK;
    let num = i128::from(num).max(1);
    i64::try_from((time + num / 2) / num).ok()
}

impl Places {
    /// The places of clips that start at `clips`, each a frame of the timeline (`standard` a second) and a picture of the
    /// title (`hd` a second); `None` when all of them are near enough.
    pub(crate) fn of(
        clips: impl Iterator<Item = (u64, u64)>,
        standard: (u32, u32),
        hd: (u32, u32),
    ) -> Option<Self> {
        let starts = clips
            .map(|(frame, picture)| Some((time_of(frame, standard)?, time_of(picture, hd)?)))
            .collect::<Option<Vec<_>>>()?;
        starts
            .iter()
            .any(|(timeline, disc)| timeline.abs_diff(*disc) > NEAR.unsigned_abs())
            .then_some(Self { starts, standard })
    }

    /// Where the time `time` of the timeline is on the disc (27 MHz from the title's start): as far behind its clip's
    /// first picture as it is behind the clip's start, and no further than the next clip's.
    pub(crate) fn time(&self, time: i64) -> i64 {
        let next = self.starts.partition_point(|(start, _)| *start <= time);
        let end = self.starts.get(next).map_or(i64::MAX, |(_, disc)| *disc);
        let (start, disc) = next
            .checked_sub(1)
            .and_then(|clip| self.starts.get(clip))
            .copied()
            .unwrap_or_default();
        disc.saturating_add(time.saturating_sub(start)).min(end)
    }

    /// The frame of the disc's standard nearest to where frame `frame` of the timeline is on the disc.
    fn frame(&self, frame: u32) -> u32 {
        let Some(time) = time_of(u64::from(frame), self.standard) else {
            return frame;
        };
        let (num, den) = self.standard;
        let per = (i128::from(den) * CLOCK).max(1);
        let found = (i128::from(self.time(time)) * i128::from(num) + per / 2).div_euclid(per);
        u32::try_from(found).unwrap_or(0)
    }

    /// Moves the subtitles of `track`, of a title whose first picture is at `first_pts` (27 MHz), with the pictures.
    pub(crate) fn move_subtitles(&self, track: &mut SubtitleTrack, first_pts: i64) {
        let moved = |time: i64| first_pts.saturating_add(self.time(time.saturating_sub(first_pts)));
        for cue in &mut track.cues {
            cue.start = moved(cue.start);
            cue.end = moved(cue.end);
        }
        // A disc's own segments are timed in 90 kHz; they stay in the order they are read.
        let mut before = i64::MIN;
        for segment in &mut track.segments {
            let time = segment.pts.saturating_mul(300);
            let by = moved(time).saturating_sub(time).div_euclid(300);
            segment.pts = segment.pts.saturating_add(by);
            segment.dts = segment.dts.saturating_add(by).max(before).min(segment.pts);
            before = segment.dts;
        }
    }

    /// `timeline` with each clip of its sound where the pictures it starts with are.
    pub(crate) fn with_sound(&self, project: &Project, timeline: &Timeline) -> Timeline {
        let mut moved = timeline.clone();
        for track in &mut moved.audio {
            let clips = track.clips();
            let mut next: Option<(u32, u32)> = None;
            // From the last one on: each ends where the one behind it starts now.
            for (number, clip) in clips.into_iter().rev() {
                let start = self.frame(clip.start);
                let mut placed = AudioClip { start, ..clip };
                if let Some((was, now)) = next
                    && now > start
                    && let Some(length) = length_of(project, &clip, self.standard)
                {
                    let end = clip.start.saturating_add(length);
                    let room = now.saturating_sub(start);
                    // One that ended there, or ran on, still does; and none runs into the next.
                    if length > room || (end >= was && clip.trim_end.is_some()) {
                        placed.trim_end = Some(clip.trim_start.saturating_add(room));
                    }
                }
                next = Some((clip.start, start));
                let _ = track.set_clip(number, placed);
            }
        }
        moved
    }
}

/// The frames (`standard` a second) `clip` sounds for, `None` when its file cannot be read.
fn length_of(project: &Project, clip: &AudioClip, standard: (u32, u32)) -> Option<u32> {
    let end = match clip.trim_end {
        Some(end) => end,
        None => {
            let asset = project.assets.get(&clip.asset)?;
            let seconds = disccraft_transcode::probe_audio_seconds(&asset.media_file()).ok()?;
            // `as` saturates, and takes what is no number as 0.
            (seconds * f64::from(standard.0) / f64::from(standard.1.max(1))).ceil() as u32
        }
    };
    Some(end.saturating_sub(clip.trim_start)).filter(|length| *length > 0)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::Places;
    use disccraft_project::{AssetId, AudioClip, AudioTrack, Project};

    const NTSC: (u32, u32) = (30_000, 1001);
    const FILM: (u32, u32) = (24_000, 1001);

    /// Clips of 42 pictures, 52.5 frames: 53 on the timeline.
    fn places(clips: u64) -> Option<Places> {
        Places::of((0..clips).map(|clip| (clip * 53, clip * 42)), NTSC, FILM)
    }

    #[test]
    fn times_go_with_the_pictures_of_their_clips() {
        // 17 ms is nearer than a picture: a title of two clips stays as it is.
        assert_eq!(places(2), None);
        let places = places(5).unwrap();
        let second = |pictures: i64| pictures * 27_000_000 * 1001 / 24_000;
        let frame = |frame: i64| frame * 27_000_000 * 1001 / 30_000;
        assert_eq!(places.time(0), 0);
        // A clip's start, and a frame behind it.
        assert_eq!(places.time(frame(3 * 53)), second(3 * 42));
        assert_eq!(places.time(frame(3 * 53 + 1)), second(3 * 42) + frame(1));
        // The last frame of a clip is not behind the next one's first picture.
        assert_eq!(places.time(frame(4 * 53) - 1), second(4 * 42));
        assert_eq!(places.time(-5), -5);
        assert!(places.time(i64::MAX) > i64::MAX / 2);
        // To the nearest frame: 1.5 frames early is 2 or 1.
        assert_eq!(places.frame(0), 0);
        assert!((3 * 53 - 2..3 * 53).contains(&places.frame(3 * 53)));
        assert_eq!(places.frame(u32::MAX), u32::MAX - 2);
    }

    #[test]
    fn subtitles_go_with_the_pictures_behind_them() {
        let places = places(9).unwrap();
        let frame = |frame: i64| frame * 27_000_000 * 1001 / 30_000;
        let second = |pictures: i64| pictures * 27_000_000 * 1001 / 24_000;
        // Read ten frames into the last clip, and shown two pictures behind it.
        let first_pts = 27_000_000;
        let (from, by) = (frame(8 * 53 + 10), frame(8 * 53) - second(8 * 42));
        assert_eq!(by, frame(4));
        let segment = |time: i64| disccraft_dvd::PgSegment {
            pts: (first_pts + time) / 300,
            dts: (first_pts + time) / 300 - 900,
            data: Vec::new(),
        };
        let mut track = disccraft_dvd::SubtitleTrack {
            language: None,
            cues: Vec::new(),
            segments: vec![segment(frame(10)), segment(from)],
        };
        let before = track.segments.clone();
        places.move_subtitles(&mut track, first_pts);
        assert_eq!(track.segments[0], before[0]);
        assert!((before[1].pts - track.segments[1].pts - by / 300).abs() <= 1);
        assert!((before[1].dts - track.segments[1].dts - by / 300).abs() <= 1);
        // A time out of range is not moved out of its order.
        track.segments[1].pts = i64::MAX;
        places.move_subtitles(&mut track, first_pts);
        assert!(track.segments[0].dts <= track.segments[1].dts);
    }

    #[test]
    fn places_out_of_range_are_not_moved() {
        assert_eq!(
            Places::of([(0, 0), (u64::MAX, 1)].into_iter(), NTSC, FILM),
            None
        );
        assert_eq!(Places::of([(0, 9)].into_iter(), (0, 0), (0, 0)), None);
    }

    #[test]
    fn a_clip_of_the_sound_ends_where_the_next_one_starts() {
        let places = places(9).unwrap();
        let clip = |index: u32| AudioClip {
            asset: AssetId(1),
            start: index * 53,
            trim_start: 100,
            trim_end: Some(153),
        };
        let first = clip(0);
        let track = AudioTrack {
            asset: first.asset,
            language: String::new(),
            stream: 0,
            start: first.start,
            trim_start: first.trim_start,
            trim_end: first.trim_end,
            more: (1..9).map(clip).collect(),
        };
        let mut project = Project::default();
        let id = project.add_empty_timeline(None).unwrap();
        project.timeline_mut(id).unwrap().audio = vec![track];
        let moved = places.with_sound(&project, project.timeline(id).unwrap());
        let clips: Vec<AudioClip> = moved.audio[0].clips().into_iter().map(|(_, c)| c).collect();
        for (index, pair) in clips.windows(2).enumerate() {
            assert_eq!(
                pair[0].start + (pair[0].trim_end.unwrap() - pair[0].trim_start),
                pair[1].start,
                "{index}"
            );
            assert_eq!(pair[0].trim_start, 100);
        }
        // 42 pictures are 52.5 frames.
        assert_eq!(clips[8].start, 8 * 105 / 2);
        assert_eq!(clips[8].trim_end, Some(153));
    }
}
