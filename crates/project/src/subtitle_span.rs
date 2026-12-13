//! M6.820: where the subtitles of a track's file are on the timeline once its video clips were edited.
//!
//! A subtitle file's times are those of the timeline it was made for. Trimming the head of a clip, taking a clip off
//! or moving it changes where the picture plays, and the subtitles go with it, as the chapters and the clip's linked
//! sound do. The file itself stays as it is (other timelines may use it, and a `.sup` or a VobSub is not rewritten):
//! the track keeps which stretches of its file are shown and how far each has moved, and everything that reads a
//! track's subtitles takes their times through [`SubtitleTrack::on_timeline`].

use crate::Tick;
use crate::model::{MAX_TIMELINE_CLIPS, SubtitleTrack};
use serde::{Deserialize, Serialize};

/// The most stretches a track keeps: an edit of each clip's both ends makes no more.
pub const MAX_SUBTITLE_SPANS: usize = MAX_TIMELINE_CLIPS * 2 + 1;

/// A stretch of a subtitle track's file that the timeline shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleSpan {
    /// Where the stretch starts, in the file's time.
    pub start: Tick,
    /// Where it ends, in the file's time (not set: with the file).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Tick>,
    /// How much later than in the file its subtitles are shown (negative: earlier).
    #[serde(default)]
    pub offset: Tick,
}

impl SubtitleSpan {
    /// The whole file at its own times.
    const WHOLE: Self = Self {
        start: Tick(0),
        end: None,
        offset: Tick(0),
    };

    /// Where the stretch starts and ends on the timeline.
    fn shown(&self) -> (i64, i64) {
        let at = |time: i64| time.saturating_add(self.offset.0);
        (at(self.start.0), self.end.map_or(i64::MAX, |end| at(end.0)))
    }

    /// The part of the stretch that is shown from `from` to `to` on the timeline.
    fn part(&self, from: i64, to: i64) -> Option<Self> {
        let (start, end) = self.shown();
        let (start, end) = (start.max(from), end.min(to));
        let file = |time: i64| Tick(time.saturating_sub(self.offset.0));
        (start < end).then(|| Self {
            start: file(start),
            end: (end < i64::MAX).then(|| file(end)),
            offset: self.offset,
        })
    }

    /// The stretch shown `by` later.
    fn moved(mut self, by: i64) -> Self {
        self.offset = Tick(self.offset.0.saturating_add(by));
        self
    }
}

impl SubtitleTrack {
    /// The stretches the track shows, in order.
    fn stretches(&self) -> Vec<SubtitleSpan> {
        if self.spans.is_empty() {
            vec![SubtitleSpan::WHOLE]
        } else {
            self.spans
                .iter()
                .copied()
                .take(MAX_SUBTITLE_SPANS)
                .collect()
        }
    }

    /// Keeps `spans` as the track's: those that go on from one another as one, and none for the whole file at its own
    /// times (a project without edits is written as before).
    pub fn set_stretches(&mut self, spans: Vec<SubtitleSpan>) {
        let mut kept: Vec<SubtitleSpan> = Vec::with_capacity(spans.len());
        for span in spans {
            match kept.last_mut() {
                Some(last) if last.offset == span.offset && last.end == Some(span.start) => {
                    last.end = span.end;
                }
                _ => kept.push(span),
            }
        }
        // A track of which nothing is left keeps an empty stretch: no stretch at all is the whole file.
        if kept.is_empty() {
            kept.push(SubtitleSpan {
                end: Some(Tick(0)),
                ..SubtitleSpan::WHOLE
            });
        }
        if kept == [SubtitleSpan::WHOLE] {
            kept.clear();
        }
        self.spans = kept;
    }

    /// When a subtitle that the file shows from `start` to `end` is shown on the timeline: `None` when it is in a part
    /// that was cut out. One of which a cut takes a part is shown for what is left of it (the longest piece, when the
    /// pieces are apart).
    #[must_use]
    pub fn on_timeline(&self, start: Tick, end: Tick) -> Option<(Tick, Tick)> {
        if self.spans.is_empty() {
            return Some((start, end));
        }
        let mut pieces: Vec<(i64, i64)> = Vec::new();
        for span in self.spans.iter().take(MAX_SUBTITLE_SPANS) {
            let from = start.0.max(span.start.0);
            let to = span.end.map_or(end.0, |limit| end.0.min(limit.0));
            let from = from.saturating_add(span.offset.0).max(0);
            let to = to.saturating_add(span.offset.0);
            if from >= to {
                continue;
            }
            match pieces.last_mut() {
                Some(last) if last.1 == from => last.1 = to,
                _ => pieces.push((from, to)),
            }
        }
        let mut longest: Option<(i64, i64)> = None;
        for piece in pieces {
            if longest.is_none_or(|(from, to)| piece.1 - piece.0 > to - from) {
                longest = Some(piece);
            }
        }
        longest.map(|(from, to)| (Tick(from), Tick(to)))
    }

    /// The times in the file of a subtitle that is to be shown from `start` to `end` on the timeline; `None` where the
    /// timeline shows no part of the file.
    #[must_use]
    pub fn in_file(&self, start: Tick, end: Tick) -> Option<(Tick, Tick)> {
        if self.spans.is_empty() {
            return Some((start, end));
        }
        let spans = || {
            self.spans
                .iter()
                .take(MAX_SUBTITLE_SPANS)
                .map(|span| (span, span.shown()))
        };
        let file = |time: Tick, span: &SubtitleSpan| Tick(time.0.saturating_sub(span.offset.0));
        let first = spans().find(|(_, (from, to))| *from <= start.0 && start.0 < *to)?;
        let last = spans().find(|(_, (from, to))| *from < end.0 && end.0 <= *to)?;
        let times = (file(start, first.0), file(end, last.0));
        (times.0.0 >= 0 && times.0 < times.1).then_some(times)
    }

    /// `duration` is taken out of the timeline at `start`: the subtitles in it go, those after it move up.
    pub(crate) fn cut(&mut self, start: Tick, duration: Tick) {
        if duration.0 <= 0 {
            return;
        }
        let end = start.0.saturating_add(duration.0);
        let mut spans = Vec::new();
        for span in self.stretches() {
            spans.extend(span.part(i64::MIN, start.0));
            spans.extend(
                span.part(end, i64::MAX)
                    .map(|span| span.moved(duration.0.saturating_neg())),
            );
        }
        self.set_stretches(spans);
    }

    /// The subtitles from `start` to `end` on the timeline go; the others stay where they are.
    pub(crate) fn clear(&mut self, start: Tick, end: Tick) {
        let mut spans = Vec::new();
        for span in self.stretches() {
            spans.extend(span.part(i64::MIN, start.0));
            spans.extend(span.part(end.0, i64::MAX));
        }
        self.set_stretches(spans);
    }

    /// A clip grows by `by`, at its head at `at` (`head`) or at its end there: what follows makes room, and the
    /// subtitles that the trim had cut off there are shown again. With nothing cut off there the subtitles of a clip
    /// that is the `last` one stay: nothing comes after its end.
    pub(crate) fn grow(&mut self, at: Tick, by: Tick, head: bool, last: bool) {
        if by.0 <= 0 {
            return;
        }
        let stretches = self.stretches();
        let cut_here = stretches.iter().any(|span| {
            let (start, end) = span.shown();
            if head { start == at.0 } else { end == at.0 }
        });
        if !head && last && !cut_here {
            return;
        }
        let mut spans: Vec<SubtitleSpan> = Vec::with_capacity(stretches.len().saturating_add(1));
        for span in stretches {
            spans.extend(span.part(i64::MIN, at.0));
            spans.extend(span.part(at.0, i64::MAX).map(|span| span.moved(by.0)));
        }
        // Where the first stretch from here on starts in the list: the ones before it are those before `at`.
        let after = spans.partition_point(|span| span.shown().0 < at.0);
        let file_start = |span: Option<&SubtitleSpan>| span.map(|span| span.start.0);
        let file_end = |span: Option<&SubtitleSpan>| {
            span.map_or(0, |span| span.end.map_or(i64::MAX, |end| end.0))
        };
        if cut_here && head {
            // As far back as the file goes, or as the stretch before it.
            let limit = file_end(after.checked_sub(1).and_then(|before| spans.get(before))).max(0);
            if let Some(span) = spans.get_mut(after) {
                let back = span.start.0.saturating_sub(by.0).max(limit);
                span.start = Tick(back.min(span.start.0));
            }
        } else if cut_here {
            let limit = file_start(spans.get(after)).unwrap_or(i64::MAX);
            if let Some(span) = after
                .checked_sub(1)
                .and_then(|before| spans.get_mut(before))
                && let Some(end) = span.end
            {
                span.end = Some(Tick(end.0.saturating_add(by.0).min(limit).max(end.0)));
            }
        }
        self.set_stretches(spans);
    }

    /// The clip that plays from `start` to `end` moves along the track by `by`, its subtitles with it; those that were
    /// shown where it plays now go. (`end` is `Tick(i64::MAX)` for the last clip: nothing comes after it.)
    pub(crate) fn move_with_clip(&mut self, (start, end): (Tick, Tick), by: Tick) {
        if by.0 == 0 {
            return;
        }
        let to = (
            start.0.saturating_add(by.0),
            if end.0 == i64::MAX {
                i64::MAX
            } else {
                end.0.saturating_add(by.0)
            },
        );
        let mut spans = Vec::new();
        for span in self.stretches() {
            let before = span.part(i64::MIN, start.0);
            let after = span.part(end.0, i64::MAX);
            for rest in [before, after].into_iter().flatten() {
                spans.extend(rest.part(i64::MIN, to.0));
                spans.extend(rest.part(to.1, i64::MAX));
            }
            spans.extend(span.part(start.0, end.0).map(|span| span.moved(by.0)));
        }
        spans.sort_by_key(|span| span.shown());
        self.set_stretches(spans);
    }

    /// What is wrong with the track's stretches, if anything: too many, or not in order.
    pub(crate) fn spans_problem(&self) -> Option<&'static str> {
        if self.spans.len() > MAX_SUBTITLE_SPANS {
            return Some("too many stretches of its file");
        }
        let mut before = (0_i64, i64::MIN);
        for span in &self.spans {
            let end = span.end.map_or(i64::MAX, |end| end.0);
            let shown = span.shown();
            if span.start.0 < before.0 || end < span.start.0 || shown.0 < before.1 {
                return Some("the stretches of its file are out of order");
            }
            before = (end, shown.1);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_SUBTITLE_SPANS, SubtitleSpan};
    use crate::{AssetId, SubtitleTrack, Tick};

    fn track() -> SubtitleTrack {
        SubtitleTrack {
            stream: 0,
            asset: AssetId(1),
            language: String::new(),
            group: 0,
            spans: Vec::new(),
        }
    }

    /// When the timeline shows what the file shows from `start` to `end`.
    fn at(track: &SubtitleTrack, start: i64, end: i64) -> Option<(i64, i64)> {
        track
            .on_timeline(Tick(start), Tick(end))
            .map(|(start, end)| (start.0, end.0))
    }

    #[test]
    fn a_cut_head_takes_its_subtitles_and_comes_back_with_them() {
        let mut one = track();
        one.cut(Tick(0), Tick(50));
        assert_eq!(at(&one, 10, 20), None);
        // Half of it is still there.
        assert_eq!(at(&one, 40, 60), Some((0, 10)));
        assert_eq!(at(&one, 130, 140), Some((80, 90)));
        assert_eq!(one.in_file(Tick(0), Tick(10)), Some((Tick(50), Tick(60))));
        // Trimmed further, and back a part of the way: the subtitles from there on are shown again.
        one.cut(Tick(0), Tick(30));
        assert_eq!(at(&one, 130, 140), Some((50, 60)));
        one.grow(Tick(0), Tick(60), true, true);
        assert_eq!(at(&one, 10, 20), None);
        assert_eq!(at(&one, 20, 30), Some((0, 10)));
        assert_eq!(at(&one, 130, 140), Some((110, 120)));
        // The whole way: the file at its own times, which a project does not write.
        one.grow(Tick(0), Tick(20), true, true);
        assert_eq!(one, track());
    }

    /// Two clips of 100: what one of them loses does not touch the subtitles of the one before it.
    #[test]
    fn each_clips_subtitles_follow_it() {
        let mut two = track();
        // The second clip's head (30), then the first one's end (20).
        two.cut(Tick(100), Tick(30));
        two.cut(Tick(80), Tick(20));
        assert_eq!(at(&two, 60, 70), Some((60, 70)));
        assert_eq!(at(&two, 85, 95), None);
        assert_eq!(at(&two, 110, 125), None);
        assert_eq!(at(&two, 140, 150), Some((90, 100)));
        // A subtitle over the join is shown for what is left on both sides of it.
        assert_eq!(at(&two, 70, 140), Some((70, 90)));
        // Each comes back on its own.
        let mut first = two.clone();
        first.grow(Tick(80), Tick(20), false, false);
        assert_eq!(at(&first, 85, 95), Some((85, 95)));
        assert_eq!(at(&first, 110, 125), None);
        assert_eq!(at(&first, 140, 150), Some((110, 120)));
        first.grow(Tick(100), Tick(30), true, true);
        assert_eq!(first, track());
        two.grow(Tick(80), Tick(30), true, true);
        assert_eq!(at(&two, 85, 95), None);
        assert_eq!(at(&two, 110, 125), Some((90, 105)));
        // The first clip taken off: the second's are where it plays now.
        two.cut(Tick(0), Tick(80));
        assert_eq!(at(&two, 60, 70), None);
        assert_eq!(at(&two, 110, 125), Some((10, 25)));
    }

    /// A last clip's end makes no room for anything: the subtitles after a point where nothing was cut stay.
    #[test]
    fn the_last_clips_end_moves_no_subtitles() {
        let mut one = track();
        one.grow(Tick(100), Tick(50), false, true);
        assert_eq!(one, track());
        one.cut(Tick(100), Tick(50));
        assert_eq!(at(&one, 120, 130), None);
        assert_eq!(at(&one, 160, 170), Some((110, 120)));
        one.grow(Tick(100), Tick(50), false, true);
        assert_eq!(one, track());
        // Between two clips what comes after moves, cut there or not.
        one.grow(Tick(100), Tick(50), false, false);
        assert_eq!(at(&one, 160, 170), Some((210, 220)));
        assert_eq!(at(&one, 60, 70), Some((60, 70)));
    }

    #[test]
    fn a_moved_clip_takes_its_subtitles_along() {
        // A timeline's only clip, two seconds later and back.
        let mut one = track();
        let last = |start| (Tick(start), Tick(i64::MAX));
        one.move_with_clip(last(0), Tick(20));
        assert_eq!(at(&one, 10, 15), Some((30, 35)));
        assert_eq!(one.in_file(Tick(5), Tick(8)), None);
        one.move_with_clip(last(20), Tick(-20));
        assert_eq!(one, track());
        // The second of two: the first one's stay; a subtitle over the join is not shown through the gap.
        let mut two = track();
        two.move_with_clip(last(100), Tick(40));
        assert_eq!(at(&two, 60, 70), Some((60, 70)));
        assert_eq!(at(&two, 110, 120), Some((150, 160)));
        assert_eq!(at(&two, 90, 130), Some((140, 170)));
        // The first one into the gap behind it.
        two.move_with_clip((Tick(0), Tick(100)), Tick(10));
        assert_eq!(at(&two, 60, 70), Some((70, 80)));
        assert_eq!(at(&two, 110, 120), Some((150, 160)));
    }

    /// Cleared, a clip leaves its place empty; with the last of its subtitles gone the track shows nothing of its
    /// file rather than all of it.
    #[test]
    fn a_cleared_clips_subtitles_go() {
        let mut two = track();
        two.clear(Tick(0), Tick(100));
        assert_eq!(at(&two, 60, 70), None);
        assert_eq!(at(&two, 110, 120), Some((110, 120)));
        two.clear(Tick(0), Tick(i64::MAX));
        assert_eq!(at(&two, 110, 120), None);
        assert!(!two.spans.is_empty());
        two.cut(Tick(0), Tick(10));
        assert_eq!(at(&two, 110, 120), None);
    }

    /// Times at the edges of what a file can hold (AGENTS.md rule 1), and a project file's stretches that cannot be.
    #[test]
    fn hostile_stretches_do_not_overflow() {
        let span = |start, end: Option<i64>, offset| SubtitleSpan {
            start: Tick(start),
            end: end.map(Tick),
            offset: Tick(offset),
        };
        for spans in [
            vec![span(i64::MIN, Some(i64::MAX), i64::MAX)],
            vec![span(i64::MAX, None, i64::MIN), span(0, Some(1), i64::MAX)],
            vec![span(5, Some(3), 0)],
            vec![span(0, None, 0); MAX_SUBTITLE_SPANS + 1],
        ] {
            let mut hostile = SubtitleTrack { spans, ..track() };
            assert!(hostile.spans_problem().is_some());
            for time in [i64::MIN, -1, 0, 1, i64::MAX] {
                let _ = hostile.on_timeline(Tick(time), Tick(i64::MAX));
                let _ = hostile.on_timeline(Tick(i64::MIN), Tick(time));
                let _ = hostile.in_file(Tick(time), Tick(i64::MAX));
                hostile.cut(Tick(time), Tick(i64::MAX));
                hostile.grow(Tick(time), Tick(i64::MAX), true, false);
                hostile.grow(Tick(time), Tick(i64::MAX), false, false);
                hostile.move_with_clip((Tick(time), Tick(i64::MAX)), Tick(i64::MIN));
                hostile.clear(Tick(i64::MIN), Tick(time));
            }
        }
        let mut edited = track();
        edited.cut(Tick(100), Tick(30));
        edited.move_with_clip((Tick(100), Tick(i64::MAX)), Tick(7));
        assert_eq!(edited.spans_problem(), None);
        assert_eq!(track().spans_problem(), None);
    }
}
