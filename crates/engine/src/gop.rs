//! Where the GOPs of an MPEG-2 video start, for placing chapters as Encore CS6 does.
//!
//! Encore puts a chapter on the first displayed frame of a GOP (docs/encore-behavior.md 7.1 and 9.9): the last
//! GOP start at or before the playhead, or the next one when a chapter is already there. Where those are is read out of
//! the file once, with what else its GOPs tell ([`disccraft_transcode::groups`]). Only streams that are used as they are
//! have GOPs to respect; an asset that is transcoded gets its GOPs from the transcode (which starts one at every chapter).

use std::path::Path;
use std::sync::Arc;

pub(crate) use disccraft_transcode::Gops;
pub(crate) use disccraft_transcode::read_groups_ahead as prefetch;

/// GOP starts of the files scanned so far. Every session of the process shares them: a file is scanned once, by the
/// thread that asks first or ahead of time ([`prefetch`]), and remembered on disk with its other facts (M6.668), so a
/// session opened later does not read the file through again.
#[derive(Default)]
pub(crate) struct GopCache;

impl GopCache {
    /// The display frame each GOP of the MPEG-2 video at `path` starts on, in order (an elementary stream, or the
    /// video of a program stream), or `None` when the file is neither (or cannot be read). When the file is being
    /// scanned ahead ([`prefetch`]), waits for that scan instead of reading the file a second time.
    #[allow(clippy::unused_self)]
    pub(crate) fn starts(&mut self, path: &Path) -> Option<Arc<Gops>> {
        disccraft_transcode::groups(path).map(|groups| Arc::clone(&groups.gops))
    }
}

/// The frame a chapter asked for at `frame` goes to: the last GOP start at or before it, or — when a chapter
/// already sits there (`taken`) — the next GOP start. `None` when no GOP start is free.
pub(crate) fn chapter_frame(
    starts: &[i64],
    frame: i64,
    taken: impl Fn(i64) -> bool,
) -> Option<i64> {
    let after = starts.partition_point(|start| *start <= frame);
    let at = after
        .checked_sub(1)
        .and_then(|index| starts.get(index).copied());
    match at {
        Some(start) if !taken(start) => Some(start),
        _ => starts.get(after).copied().filter(|start| !taken(*start)),
    }
}

#[cfg(test)]
mod tests {
    use super::chapter_frame;

    #[test]
    fn a_chapter_goes_to_the_gop_before_it_or_the_next_free_one() {
        // NTSC clip with a GOP every 13 frames, as measured in Encore CS6.
        let starts: Vec<i64> = (0..10).map(|gop| gop * 13).collect();
        let free = |_: i64| false;
        assert_eq!(chapter_frame(&starts, 13, free), Some(13));
        assert_eq!(chapter_frame(&starts, 25, free), Some(13));
        assert_eq!(chapter_frame(&starts, 26, free), Some(26));
        // The GOP before is taken (the first chapter sits on frame 0): the next one.
        assert_eq!(chapter_frame(&starts, 5, |frame| frame == 0), Some(13));
        assert_eq!(chapter_frame(&starts, 30, |frame| frame == 26), Some(39));
        // Both taken, or past the last GOP with it taken: nowhere.
        assert_eq!(
            chapter_frame(&starts, 30, |frame| frame == 26 || frame == 39),
            None
        );
        assert_eq!(chapter_frame(&starts, 500, |frame| frame == 117), None);
        assert_eq!(chapter_frame(&starts, 500, free), Some(117));
    }
}
