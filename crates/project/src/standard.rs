//! The disc's TV standard changed in a project that has timelines already (M6.905). Where a clip is trimmed and what is
//! in front of it, where a sound starts and which part of it plays are counted in frames of the disc's standard, and
//! the chapters are on its frames. Until M6.905 only the setting changed: the frames stayed the same numbers, so from
//! NTSC to PAL a clip cut to 5 to 15 seconds became 6 to 18 seconds, and the chapters stood between two frames, at
//! other pictures than before.

use crate::model::{AudioTrack, ClipTrim, Project, Timeline, VideoStandard};
use filmcraft_time::{FrameRate, Tick};

/// Frames of one rate as frames of another: the one nearest to the same moment.
#[derive(Clone, Copy)]
struct Frames {
    from: FrameRate,
    to: FrameRate,
}

impl Frames {
    fn time(self, time: Tick) -> Tick {
        // First the frame it was on, so that two things on one frame are on one frame again.
        self.to.snap_nearest(
            self.from
                .tick_of(self.from.frame_at(self.from.snap_nearest(time))),
        )
    }

    fn frame(self, frame: u32) -> u32 {
        let moved = self
            .to
            .frame_at(self.time(self.from.tick_of(i64::from(frame))));
        u32::try_from(moved.max(0)).unwrap_or(u32::MAX)
    }

    /// The frame not before the moment of `frame`.
    fn frame_after(self, frame: u32) -> u32 {
        let moved = self.frame(frame);
        let early = self.to.tick_of(i64::from(moved)) < self.from.tick_of(i64::from(frame));
        moved.saturating_add(u32::from(early))
    }

    /// The length of what is from `start` to `start + length`, so that what follows it stays next to it; a frame at
    /// least.
    fn length(self, start: u32, length: u32) -> u32 {
        self.frame(start.saturating_add(length))
            .saturating_sub(self.frame(start))
            .max(1)
    }
}

impl Timeline {
    fn change_rate(&mut self, frames: Frames) {
        // Where the clips are, in frames from the end of the last one whose length is its file's.
        let mut at = 0_u32;
        for clip in 0..=self.more_video.len() {
            if let Some(gap) = self.video_gaps.get_mut(clip)
                && *gap > 0
            {
                let moved = frames.length(at, *gap);
                at = at.saturating_add(*gap);
                *gap = moved;
            }
            let trim = self.video_trim(clip);
            let start = frames.frame(trim.start);
            let end = match trim.end {
                Some(end) => {
                    let length = end.saturating_sub(trim.start);
                    let moved = frames.length(at, length);
                    at = at.saturating_add(length);
                    Some(start.saturating_add(moved))
                }
                None => {
                    at = 0;
                    None
                }
            };
            if let Some(slot) = self.video_trims.get_mut(clip) {
                *slot = ClipTrim { start, end };
            }
        }
        for track in &mut self.audio {
            change_track(track, frames);
        }
        let mut last = None;
        for chapter in &mut self.chapters {
            let mut time = frames.time(chapter.time);
            // Two chapters a frame apart stay two.
            if let Some(last) = last
                && time <= last
            {
                time = frames
                    .to
                    .tick_of(frames.to.frame_at(last).saturating_add(1));
            }
            chapter.time = time;
            chapter.poster = chapter.poster.map(|poster| frames.time(poster));
            last = Some(time);
        }
    }
}

/// The clips of `track` at the same times: one right after another stays so, and none reaches into the next.
fn change_track(track: &mut AudioTrack, frames: Frames) {
    let mut after_whole = false;
    for (number, mut clip) in track.clips() {
        let start = clip.start;
        clip.start = if after_whole {
            frames.frame_after(start)
        } else {
            frames.frame(start)
        };
        let from = clip.trim_start;
        clip.trim_start = frames.frame(from);
        clip.trim_end = clip.trim_end.map(|end| {
            let end = frames.frame(start.saturating_add(end.saturating_sub(from)));
            clip.trim_start
                .saturating_add(end.saturating_sub(clip.start).max(1))
        });
        after_whole = clip.trim_end.is_none();
        let _ = track.set_clip(number, clip);
    }
}

impl Project {
    /// Changes the disc's TV standard (M6.905): what the timelines count in its frames keeps its time, to the nearest
    /// frame of the new one, and the chapters, their poster frames and the manual layer break stand on its frames.
    pub fn set_standard(&mut self, standard: VideoStandard) {
        let from = self.settings.frame_rate();
        self.settings.standard = standard;
        let to = self.settings.frame_rate();
        if from == to {
            return;
        }
        let frames = Frames { from, to };
        for timeline in self.timelines.values_mut() {
            timeline.change_rate(frames);
        }
        if let Some(point) = &mut self.settings.layer_break {
            point.time = frames.time(point.time);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::model::{AudioClip, AudioTrack, Chapter, ClipTrim, Project, Timeline};
    use crate::{LayerBreakPoint, VideoStandard};
    use filmcraft_time::{FrameRate, Tick};
    use std::error::Error;
    use std::path::Path;

    const NTSC: FrameRate = FrameRate::FPS_29_97;
    const PAL: FrameRate = FrameRate::FPS_25;

    /// Where the clips of `timeline` start and end, frames (all trimmed), and what each starts with.
    fn video(timeline: &Timeline) -> Vec<(u32, u32, u32)> {
        let mut at = 0;
        (0..=timeline.more_video.len())
            .map(|clip| {
                let trim = timeline.video_trim(clip);
                let start = at + timeline.video_gap(clip);
                at = start + trim.end.unwrap() - trim.start;
                (start, at, trim.start)
            })
            .collect()
    }

    fn chapters(timeline: &Timeline, rate: FrameRate) -> Vec<i64> {
        timeline
            .chapters
            .iter()
            .map(|chapter| {
                let frame = rate.frame_at(chapter.time);
                assert_eq!(rate.tick_of(frame), chapter.time, "between two frames");
                frame
            })
            .collect()
    }

    #[test]
    fn a_timeline_keeps_its_times_under_the_other_standard() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(Path::new("film.mkv"))?;
        let id = project.add_timeline(asset, None)?;
        let timeline = project.timelines.get_mut(&id).ok_or("timeline")?;
        // 60 clips of 101 frames: the rounding of one (84.25 frames) must not add up.
        timeline.more_video = vec![asset; 59];
        timeline.video_trims = vec![
            ClipTrim {
                start: 150,
                end: Some(251)
            };
            60
        ];
        timeline.video_gaps = vec![0, 0, 45];
        timeline.chapters = [0, 101, 102, 202 + 45, 59 * 101 + 45]
            .into_iter()
            .map(|frame| Chapter {
                time: NTSC.tick_of(frame),
                name: String::new(),
                poster: Some(NTSC.tick_of(frame + 30)),
            })
            .collect();
        timeline.audio = vec![AudioTrack {
            start: 101,
            trim_start: 10,
            trim_end: Some(111),
            more: vec![
                AudioClip {
                    asset,
                    start: 202,
                    trim_start: 33,
                    trim_end: None,
                },
                AudioClip {
                    asset,
                    start: 1_001,
                    trim_start: 0,
                    trim_end: Some(77),
                },
            ],
            ..AudioTrack::of(asset)
        }];
        project.settings.layer_break = Some(LayerBreakPoint {
            timeline: id,
            time: NTSC.tick_of(247),
        });
        let before = project.clone();

        project.set_standard(VideoStandard::Pal);
        let pal = |frame: f64| frame * 1001.0 / 30000.0 * 25.0;
        let timeline = project.timeline(id).ok_or("timeline")?;
        let old = before.timeline(id).ok_or("timeline")?;
        for (now, was) in video(timeline).iter().zip(video(old)) {
            for (now, was) in [(now.0, was.0), (now.1, was.1), (now.2, was.2)] {
                let off = f64::from(now) - pal(f64::from(was));
                assert!(off.abs() <= 0.5, "{was} became {now}");
            }
        }
        // On the clips' first pictures still, and two a frame apart still two.
        let clips = video(timeline);
        assert_eq!(
            chapters(timeline, PAL),
            [
                0,
                i64::from(clips[1].0),
                i64::from(clips[1].0) + 1,
                i64::from(clips[2].0),
                i64::from(clips[59].0)
            ]
        );
        let poster = timeline.chapters[1].poster.ok_or("poster")?;
        assert_eq!(poster, PAL.tick_of(109));
        let point = project.settings.layer_break.ok_or("layer break")?;
        assert_eq!(point.time, PAL.tick_of(i64::from(clips[2].0)));
        let sounds = timeline.audio[0].clips();
        let sounds: Vec<(u32, u32, Option<u32>)> = sounds
            .iter()
            .map(|(_, clip)| (clip.start, clip.trim_start, clip.trim_end))
            .collect();
        // The second starts where the first ends; the third, after one that plays to its file's end, not before its
        // time (835.0008 frames).
        assert_eq!(
            sounds,
            [(84, 8, Some(93)), (169, 28, None), (836, 0, Some(63))]
        );

        // The same standard again changes nothing, and back again every clip is where it was, to a frame.
        let now = project.clone();
        project.set_standard(VideoStandard::Pal);
        assert_eq!(project, now);
        project.set_standard(VideoStandard::Ntsc);
        let back = project.timeline(id).ok_or("timeline")?;
        for (now, was) in video(back).iter().zip(video(old)) {
            assert!(now.0.abs_diff(was.0) <= 1 && now.1.abs_diff(was.1) <= 1);
        }
        assert_eq!(chapters(back, NTSC).len(), 5);
        Ok(())
    }

    #[test]
    fn any_numbers_are_taken() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(Path::new("film.mkv"))?;
        let id = project.add_timeline(asset, None)?;
        let timeline = project.timelines.get_mut(&id).ok_or("timeline")?;
        timeline.more_video = vec![asset];
        timeline.video_trims = vec![
            ClipTrim {
                start: u32::MAX,
                end: Some(0),
            },
            ClipTrim {
                start: 0,
                end: Some(u32::MAX),
            },
        ];
        timeline.video_gaps = vec![u32::MAX; 5];
        timeline.audio = vec![AudioTrack {
            start: u32::MAX,
            trim_start: u32::MAX,
            trim_end: Some(u32::MAX),
            ..AudioTrack::of(asset)
        }];
        for time in [i64::MIN, -1, i64::MAX, i64::MAX] {
            timeline.chapters.push(Chapter {
                time: Tick(time),
                name: String::new(),
                poster: Some(Tick(time)),
            });
        }
        project.set_standard(VideoStandard::Pal);
        project.set_standard(VideoStandard::Ntsc);
        Ok(())
    }
}
