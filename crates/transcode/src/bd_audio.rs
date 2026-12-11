//! A Blu-ray playlist's sound stream taken out of its clips frame by frame, as it is, into a file of its frames that a
//! DVD and a Blu-ray carry as they are: a DTS stream's core frames (M6.591, [`crate::bd_dts`]) and the Dolby Digital
//! frames a Dolby TrueHD stream carries beside its own (M6.736, [`crate::bd_ac3`]). What the frames of an access unit
//! (one PES packet's payload) are is the kind's ([`Frames`]); how they are laid is the same for both.
//!
//! Each part (a play item) gives the frames whose time falls in its span, laid one after another from the timeline's
//! start: at a join a frame is left out where the frames before already cover its time, and the first frame is the one
//! that plays at the part's start. The track is not moved or padded (DiscCraft does not make such frames), so sound
//! that starts after its picture starts with it.

use std::io::Write;
use std::ops::Range;
use std::path::Path;

use craft_media::ReadSeekSource;
use craft_media::mpegts::{File, StreamId};

use crate::{BdSubtitlePart, TranscodeError};

/// The most units read from one clip's stream.
const MAX_UNITS: usize = 20_000_000;

/// A kind of frames taken out of a Blu-ray's sound stream.
pub(crate) struct Frames {
    /// What they are, as the errors name them (`DTS core`).
    pub(crate) name: &'static str,
    /// The extension of the file they go into (`dts`).
    pub(crate) extension: &'static str,
    /// The frames an access unit (one PES packet's payload) holds, in order: where each lies in it and how long it
    /// plays (90 kHz). None when it holds none of them.
    pub(crate) of_unit: fn(&[u8]) -> Vec<(Range<usize>, i64)>,
    /// What every frame of one stream has alike (`None` when a frame does not say).
    pub(crate) form: fn(&[u8]) -> Option<u32>,
    /// The largest file written.
    pub(crate) max_bytes: u64,
}

/// Which of a part's frames go on (by their place in `frames`: their time on the clip and how long they play), laid
/// from `out` (90 kHz on the timeline, where the frames before end): those from the one playing at the part's start
/// (or at `out`, past it) to the last that starts before the part's end. Gives them and where they end.
fn kept_frames(
    frames: &[(i64, i64)],
    part: (i64, i64, i64),
    out: Option<i64>,
) -> (Vec<usize>, Option<i64>) {
    let (from, to, at) = part;
    let mut kept = Vec::new();
    let mut end = out;
    for (index, (pts, ticks)) in frames.iter().enumerate() {
        let half = ticks / 2;
        // Where this frame plays on the timeline.
        let place = pts.saturating_sub(from).saturating_add(at);
        let starts_in = *pts > from.saturating_sub(half) && *pts < to.saturating_sub(half);
        let after = end.is_none_or(|end| place > end.saturating_sub(half));
        if starts_in && after {
            kept.push(index);
            let laid = end.unwrap_or(place.max(0));
            end = Some(laid.saturating_add(*ticks));
        }
    }
    (kept, end)
}

/// The frames of `kind` of stream `stream` of a clip (in its units' payloads), each with its time and how long it
/// plays. A unit's frames after its first follow it; a unit without a time follows the frame before it.
fn clip_frames(
    file: &File,
    source: &ReadSeekSource<std::fs::File>,
    stream: usize,
    (from, to): (i64, i64),
    (kind, go_on): (&Frames, &dyn Fn() -> bool),
) -> Result<Option<Vec<(Vec<u8>, i64, i64)>>, String> {
    let Some(units) = file.streams.get(stream).map(|stream| &stream.units) else {
        return Ok(Some(Vec::new()));
    };
    let mut frames = Vec::new();
    let mut last = None::<(i64, i64)>;
    for (index, unit) in units.iter().enumerate().take(MAX_UNITS) {
        if index % 4096 == 0 && !go_on() {
            return Ok(None);
        }
        let pts = match (unit.pts, last) {
            (Some(pts), _) => pts,
            (None, Some((pts, ticks))) => pts.saturating_add(ticks),
            (None, None) => continue,
        };
        // Past the part's span (a frame's length after its end): nothing more.
        if pts >= to.saturating_add(90_000) {
            break;
        }
        if pts < from.saturating_sub(90_000) {
            last = Some((pts, 0));
            continue;
        }
        let payload = file
            .read_unit(source, stream, index)
            .map_err(|error| error.to_string())?;
        let mut at = pts;
        for (range, ticks) in (kind.of_unit)(&payload) {
            let Some(frame) = payload.get(range) else {
                continue;
            };
            frames.push((frame.to_vec(), at, ticks));
            last = Some((at, ticks));
            at = at.saturating_add(ticks);
        }
    }
    Ok(Some(frames))
}

/// Takes the frames of `kind` in the stream on PID `pid` of a playlist's `parts` (in play order) out of their clips
/// into `out`, the first playing at the timeline's start. Gives the frames written.
///
/// # Errors
///
/// [`TranscodeError::Unsupported`] when the stream holds none of them; [`TranscodeError::Decode`] when a clip cannot be
/// read, the frames are not one stream, `go_on` stopped it, or the file cannot be written.
pub(crate) fn extract(
    parts: &[BdSubtitlePart],
    pid: u16,
    out: &Path,
    go_on: &dyn Fn() -> bool,
    kind: &Frames,
) -> Result<usize, TranscodeError> {
    let name = kind.name;
    let fail = |message: String| TranscodeError::Decode(format!("{}: {message}", out.display()));
    let stopped = || fail("stopped".to_owned());
    let partial = out.with_extension(format!("{}.part", kind.extension));
    let created = std::fs::File::create(&partial).map_err(|error| fail(error.to_string()))?;
    let mut writer = std::io::BufWriter::with_capacity(1 << 20, created);
    let mut written = 0usize;
    let mut bytes = 0u64;
    let mut form: Option<Option<u32>> = None;
    let mut end: Option<i64> = None;
    let result = (|| -> Result<(), TranscodeError> {
        for part in parts {
            if !go_on() {
                return Err(stopped());
            }
            let (source, file) = crate::ts_index::open(&part.file).ok_or_else(|| {
                fail(format!("{} is not a transport stream", part.file.display()))
            })?;
            // A clip without the stream (a play item that lists none) adds nothing.
            let Some(stream) = file
                .streams
                .iter()
                .position(|stream| matches!(stream.id, StreamId::Pid(found) if found == pid))
            else {
                continue;
            };
            let Some(frames) =
                clip_frames(&file, &source, stream, (part.from, part.to), (kind, go_on))
                    .map_err(fail)?
            else {
                return Err(stopped());
            };
            let times: Vec<(i64, i64)> = frames
                .iter()
                .map(|(_, pts, ticks)| (*pts, *ticks))
                .collect();
            let (kept, laid_end) = kept_frames(&times, (part.from, part.to, part.at), end);
            end = laid_end;
            for index in kept {
                let Some((frame, _, _)) = frames.get(index) else {
                    continue;
                };
                // Every frame is of the same stream as the first.
                let this = (kind.form)(frame);
                if *form.get_or_insert(this) != this {
                    return Err(fail(format!("the {name} frames change their format")));
                }
                bytes = bytes.saturating_add(u64::try_from(frame.len()).unwrap_or(u64::MAX));
                if bytes > kind.max_bytes {
                    return Err(fail(format!("the {name} stream is too large")));
                }
                writer
                    .write_all(frame)
                    .map_err(|error| fail(error.to_string()))?;
                written += 1;
            }
        }
        if written == 0 {
            return Err(TranscodeError::Unsupported(format!(
                "{}: the stream {pid:#06x} holds no {name} frames",
                out.display()
            )));
        }
        writer.flush().map_err(|error| fail(error.to_string()))
    })();
    drop(writer);
    if let Err(error) = result {
        let _ = std::fs::remove_file(&partial);
        return Err(error);
    }
    std::fs::rename(&partial, out).map_err(|error| fail(error.to_string()))?;
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::kept_frames;

    #[test]
    fn the_frames_of_joined_parts_keep_their_time() {
        // Frames of 960 ticks from 0 on a clip; the part plays 4,000 to 10,000 and lies at 0 on the timeline.
        let frames: Vec<(i64, i64)> = (0..20).map(|n| (n * 960, 960)).collect();
        let (kept, end) = kept_frames(&frames, (4_000, 10_000, 0), None);
        // The frame playing at 4,000 (3,840) to the last starting before the end (9,600 is not: 9,600 > 9,520).
        assert_eq!(kept, [4, 5, 6, 7, 8, 9]);
        assert_eq!(end, Some(6 * 960));
        // The next part, from 2,000 on another clip, laid where the first ends (6,000 on the timeline): its
        // frames from the one that plays at its own start, none twice.
        let (kept, end) = kept_frames(&frames, (2_000, 5_000, 6_000), end);
        assert_eq!(kept, [2, 3, 4]);
        assert_eq!(end, Some(9 * 960));
    }
}
