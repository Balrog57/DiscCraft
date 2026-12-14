//! BD の PG / IG セグメントの符号化と、IG の読み取り（[`read`]: プレビューがビルドしたクリップのメニューの
//! ボタンとコマンドを読む。書き出しと同じグラフィックスストリームの形の逆）。
//!
//! 層: L0（docs/architecture.md §5）。
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::error::Error;
use std::fmt;

pub mod ig;
pub mod read;
mod rle;
mod segment;
mod timing;

pub use rle::{rle_decode, rle_encode};
pub use segment::{
    Composition, CompositionObject, PaletteEntry, Window, end, entry_to_rgba, name_frame_rate,
    number_compositions, ods, pcs, pds, rgba_to_entry, wds,
};
pub use timing::time_display_sets;

/// PGS encoding error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgsError(
    /// Error message.
    pub String,
);

impl fmt::Display for PgsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for PgsError {}

/// One subtitle: a bitmap shown from `start` to `end` (90 kHz).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subtitle {
    /// Start presentation timestamp in 90 kHz units.
    pub start: u64,
    /// End presentation timestamp in 90 kHz units.
    pub end: u64,
    /// X coordinate of the bitmap.
    pub x: u16,
    /// Y coordinate of the bitmap.
    pub y: u16,
    /// Bitmap width.
    pub width: u16,
    /// Bitmap height.
    pub height: u16,
    /// Palette indices, row-major.
    pub pixels: Vec<u8>,
    /// Palette entries used by this subtitle.
    pub palette: Vec<PaletteEntry>,
    /// M6.551: shown even with subtitles off ([`CompositionObject::forced`]; a DVD subpicture's forced start).
    pub forced: bool,
}

/// A segment with its time stamps (90 kHz).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimedSegment {
    /// Presentation timestamp.
    pub pts: u64,
    /// Decode timestamp.
    pub dts: u64,
    /// Encoded segment bytes.
    pub data: Vec<u8>,
}

/// M6.943: the colours of a subtitle from a time on ([`encode_changing_subtitles`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteStep {
    /// From when on, in 90 kHz units: after the subtitle's start and before its end.
    pub at: u64,
    /// Its palette from then on: each entry it shows.
    pub palette: Vec<PaletteEntry>,
}

fn err(message: &str) -> PgsError {
    PgsError(message.to_string())
}

fn timed_segments(pts: u64, segments: Vec<Vec<u8>>) -> Vec<TimedSegment> {
    segments
        .into_iter()
        .map(|data| TimedSegment {
            pts,
            dts: pts,
            data,
        })
        .collect()
}

fn check_subtitle_order(sub: &Subtitle, previous_end: Option<u64>) -> Result<(), PgsError> {
    if sub.end < sub.start {
        return Err(err("subtitle end is before start"));
    }

    if let Some(previous) = previous_end
        && sub.start < previous
    {
        return Err(err("subtitles overlap"));
    }

    Ok(())
}

fn validate_geometry(sub: &Subtitle, video_width: u16, video_height: u16) -> Result<(), PgsError> {
    let x_end = u32::from(sub.x)
        .checked_add(u32::from(sub.width))
        .ok_or_else(|| err("subtitle x overflow"))?;
    if x_end > u32::from(video_width) {
        return Err(err("subtitle lies outside video width"));
    }

    let y_end = u32::from(sub.y)
        .checked_add(u32::from(sub.height))
        .ok_or_else(|| err("subtitle y overflow"))?;
    if y_end > u32::from(video_height) {
        return Err(err("subtitle lies outside video height"));
    }

    Ok(())
}

/// The one object that shows `sub`.
fn shown_object(sub: &Subtitle) -> CompositionObject {
    CompositionObject {
        object_id: 0,
        window_id: 0,
        x: sub.x,
        y: sub.y,
        forced: sub.forced,
    }
}

/// M6.943: the display set that gives `sub` the colours of `step`, its palette's version `version`.
fn step_set(
    sub: &Subtitle,
    step: &PaletteStep,
    (number, version): (u16, u8),
    (width, height): (u16, u16),
) -> Result<Vec<TimedSegment>, PgsError> {
    let composition = Composition {
        width,
        height,
        number,
        state: 0x00,
        palette_update: true,
        palette_id: 0,
        objects: vec![shown_object(sub)],
    };
    let segments = vec![pcs(&composition)?, pds(0, version, &step.palette)?, end()];
    Ok(timed_segments(step.at, segments))
}

fn start_set(
    sub: &Subtitle,
    number: u16,
    video_width: u16,
    video_height: u16,
) -> Result<Vec<TimedSegment>, PgsError> {
    let rle = rle_encode(sub.width, sub.height, &sub.pixels)?;

    let composition = Composition {
        width: video_width,
        height: video_height,
        number,
        state: 0x80,
        palette_update: false,
        palette_id: 0,
        objects: vec![shown_object(sub)],
    };

    let window = Window {
        id: 0,
        x: sub.x,
        y: sub.y,
        width: sub.width,
        height: sub.height,
    };

    let mut segments = Vec::new();
    segments.push(pcs(&composition)?);
    segments.push(wds(&[window])?);
    segments.push(pds(0, 0, &sub.palette)?);
    segments.extend(ods(0, 0, sub.width, sub.height, &rle)?);
    segments.push(end());

    Ok(timed_segments(sub.start, segments))
}

fn end_set(
    sub: &Subtitle,
    number: u16,
    video_width: u16,
    video_height: u16,
) -> Result<Vec<TimedSegment>, PgsError> {
    let composition = Composition {
        width: video_width,
        height: video_height,
        number,
        state: 0x00,
        palette_update: false,
        palette_id: 0,
        objects: Vec::new(),
    };

    let window = Window {
        id: 0,
        x: sub.x,
        y: sub.y,
        width: sub.width,
        height: sub.height,
    };

    let segments = vec![pcs(&composition)?, wds(&[window])?, end()];

    Ok(timed_segments(sub.end, segments))
}

/// Encode a subtitle track: for each subtitle, at `start` a display set PCS (epoch start, composition number n, one object at x/y
/// in window 0) + WDS (window 0 = the bitmap rectangle) + PDS (palette 0, version 0) + ODS (object 0, version 0) + END; at `end` a
/// display set PCS (normal state 0x00, next composition number, no objects) + WDS (same window) + END, left out when the next
/// subtitle starts there: its epoch takes the place of what is shown. The composition number counts the display sets (and wraps at
/// 16 bits). pts = dts for every segment: when they are decoded is [`time_display_sets`]' to say.
/// Subtitles must be sorted and not overlap (else Err); the bitmap must lie inside the video size.
pub fn encode_subtitles(
    subtitles: &[Subtitle],
    video_width: u16,
    video_height: u16,
) -> Result<Vec<TimedSegment>, PgsError> {
    encode(
        subtitles.iter().map(|one| (one, &[][..])),
        video_width,
        video_height,
    )
}

/// M6.943: [`encode_subtitles`] of subtitles that change their colours while they are up (they fade), each with its steps
/// in their order: at each a display set PCS (normal state, the palette alone changes, the same object) + PDS (palette 0,
/// its next version) + END. The picture is not sent again.
///
/// # Errors
///
/// As [`encode_subtitles`], and when a step is not after the one before it or not while its subtitle is up.
pub fn encode_changing_subtitles(
    subtitles: &[(Subtitle, Vec<PaletteStep>)],
    video_width: u16,
    video_height: u16,
) -> Result<Vec<TimedSegment>, PgsError> {
    encode(
        subtitles.iter().map(|(one, steps)| (one, steps.as_slice())),
        video_width,
        video_height,
    )
}

/// [`encode_changing_subtitles`] of `subtitles`, each with its steps.
fn encode<'a>(
    subtitles: impl Iterator<Item = (&'a Subtitle, &'a [PaletteStep])>,
    video_width: u16,
    video_height: u16,
) -> Result<Vec<TimedSegment>, PgsError> {
    let mut subtitles = subtitles.peekable();
    let mut output = Vec::new();
    let mut previous_end: Option<u64> = None;
    let mut number = 0u16;

    while let Some((sub, steps)) = subtitles.next() {
        check_subtitle_order(sub, previous_end)?;
        validate_geometry(sub, video_width, video_height)?;

        let mut start = start_set(sub, number, video_width, video_height)?;
        output.append(&mut start);
        number = number.wrapping_add(1);

        let mut before = sub.start;
        for (version, step) in (1_u64..).zip(steps) {
            if step.at <= before || step.at >= sub.end {
                return Err(err("subtitle changes out of its time"));
            }
            before = step.at;
            // The version counts the palettes of the epoch, in 8 bits.
            let version = (version & 0xFF) as u8;
            output.extend(step_set(
                sub,
                step,
                (number, version),
                (video_width, video_height),
            )?);
            number = number.wrapping_add(1);
        }

        if subtitles
            .peek()
            .is_none_or(|(next, _)| next.start != sub.end)
        {
            let mut end = end_set(sub, number, video_width, video_height)?;
            output.append(&mut end);
            number = number.wrapping_add(1);
        }

        previous_end = Some(sub.end);
    }

    Ok(output)
}

/// Serialize segments as a `.sup` file ("PG" + pts u32 + dts u32 + segment).
pub fn to_sup(segments: &[TimedSegment]) -> Vec<u8> {
    let mut output = Vec::new();

    for segment in segments {
        output.push(b'P');
        output.push(b'G');

        let pts_bytes = segment.pts.to_be_bytes();
        output.extend(pts_bytes.iter().skip(4).copied());

        let dts_bytes = segment.dts.to_be_bytes();
        output.extend(dts_bytes.iter().skip(4).copied());

        output.extend_from_slice(&segment.data);
    }

    output
}

#[cfg(test)]
mod tests {
    use super::{
        PaletteEntry, PaletteStep, Subtitle, TimedSegment, encode_changing_subtitles,
        encode_subtitles, to_sup,
    };

    fn sample_subtitle(start: u64, end: u64) -> Subtitle {
        Subtitle {
            start,
            end,
            x: 0,
            y: 0,
            width: 2,
            height: 2,
            pixels: vec![0u8, 1, 2, 3],
            palette: vec![PaletteEntry {
                id: 0,
                y: 16,
                cr: 128,
                cb: 128,
                alpha: 255,
            }],
            forced: false,
        }
    }

    /// The segment types, times and composition numbers (a PCS's) of `segments`.
    fn listed(segments: &[TimedSegment]) -> Vec<(u8, u64, Option<u16>)> {
        segments
            .iter()
            .map(|segment| {
                let kind = segment.data.first().copied().unwrap_or(0);
                // Type (1), length (2), width (2), height (2), frame rate (1), then the composition number.
                let number = match (kind, segment.data.get(8..10)) {
                    (0x16, Some(&[high, low])) => Some(u16::from_be_bytes([high, low])),
                    _ => None,
                };
                (kind, segment.pts, number)
            })
            .collect()
    }

    #[test]
    fn two_subtitles_emit_start_and_end_sets() {
        let subtitles = vec![sample_subtitle(0, 100), sample_subtitle(150, 200)];
        let segments = encode_subtitles(&subtitles, 4, 4).unwrap_or_default();
        // Each subtitle emits five start segments and three end segments; the display sets are counted.
        assert_eq!(
            listed(&segments),
            [
                (0x16, 0, Some(0)),
                (0x17, 0, None),
                (0x14, 0, None),
                (0x15, 0, None),
                (0x80, 0, None),
                (0x16, 100, Some(1)),
                (0x17, 100, None),
                (0x80, 100, None),
                (0x16, 150, Some(2)),
                (0x17, 150, None),
                (0x14, 150, None),
                (0x15, 150, None),
                (0x80, 150, None),
                (0x16, 200, Some(3)),
                (0x17, 200, None),
                (0x80, 200, None),
            ]
        );
    }

    /// M6.943: a subtitle that changes its colours while it is up sends its palette again, not its picture; the player is
    /// told that nothing else changes (palette_update_flag, the byte behind the composition state).
    #[test]
    fn a_subtitle_changes_its_palette_while_it_is_up() {
        let step = |at: u64, alpha: u8| PaletteStep {
            at,
            palette: vec![PaletteEntry {
                id: 0,
                y: 16,
                cr: 128,
                cb: 128,
                alpha,
            }],
        };
        let fading = |steps: Vec<PaletteStep>| {
            encode_changing_subtitles(
                &[
                    (sample_subtitle(0, 100), steps),
                    (sample_subtitle(100, 200), Vec::new()),
                ],
                4,
                4,
            )
        };
        let segments = fading(vec![step(40, 128), step(70, 0)]).unwrap();
        assert_eq!(
            listed(&segments)[5..12],
            [
                (0x16, 40, Some(1)),
                (0x14, 40, None),
                (0x80, 40, None),
                (0x16, 70, Some(2)),
                (0x14, 70, None),
                (0x80, 70, None),
                (0x16, 100, Some(3)),
            ]
        );
        // The state, the flag, the palette and the count of objects of each composition.
        let compositions: Vec<&[u8]> = segments
            .iter()
            .filter(|segment| segment.data.first() == Some(&0x16))
            .map(|segment| &segment.data[10..14])
            .collect();
        assert_eq!(
            compositions,
            [
                [0x80, 0x00, 0, 1],
                [0x00, 0x80, 0, 1],
                [0x00, 0x80, 0, 1],
                [0x80, 0x00, 0, 1],
                [0x00, 0x00, 0, 0],
            ]
        );
        // The palette, its version and the entry's contrast.
        assert_eq!(segments[6].data[3..], [0, 1, 0, 16, 128, 128, 128]);
        assert_eq!(segments[9].data[3..], [0, 2, 0, 16, 128, 128, 0]);
        for steps in [vec![step(0, 1)], vec![step(100, 1)], vec![step(50, 1); 2]] {
            assert!(fading(steps).is_err());
        }
    }

    // M6.805: two display sets at the same time (one that clears the screen, one that fills it) would leave it to
    // the player which of them is seen, and a line that both subtitles show would blink.
    #[test]
    fn a_subtitle_that_follows_at_once_replaces_the_one_before() {
        let subtitles = vec![sample_subtitle(0, 100), sample_subtitle(100, 200)];
        let segments = encode_subtitles(&subtitles, 4, 4).unwrap_or_default();
        let sets: Vec<_> = listed(&segments)
            .into_iter()
            .filter(|(kind, _, _)| *kind == 0x16)
            .map(|(_, pts, number)| (pts, number))
            .collect();
        assert_eq!(sets, [(0, Some(0)), (100, Some(1)), (200, Some(2))]);
    }

    #[test]
    fn overlapping_subtitles_are_rejected() {
        let subtitles = vec![sample_subtitle(0, 10), sample_subtitle(5, 15)];
        assert!(encode_subtitles(&subtitles, 4, 4).is_err());
    }

    #[test]
    fn outside_video_is_rejected() {
        let subtitles = vec![sample_subtitle(0, 10)];
        assert!(encode_subtitles(&subtitles, 1, 1).is_err());
    }

    #[test]
    fn sup_header_uses_low_32_bits() {
        let segment = TimedSegment {
            pts: 0x1234_5678,
            dts: 0x9abc_def0,
            data: vec![0x14u8, 0x00, 0x00],
        };

        let sup = to_sup(&[segment]);
        let expected = vec![
            b'P', b'G', 0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0, 0x14, 0x00, 0x00,
        ];

        assert_eq!(sup, expected);
    }
}
