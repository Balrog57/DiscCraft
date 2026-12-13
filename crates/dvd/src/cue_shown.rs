//! M6.821: the picture a drawn subtitle track has on the disc at one moment, for the Monitor and the preview.
//!
//! Drawing a whole track takes too long for a window, so only the subtitles that decide the picture are drawn: those
//! shown at that moment, and those that were shown when one of them appeared (a subtitle moves clear of the ones
//! already there, see `cue_layout`).

use crate::DvdError;
use crate::cue_layout::{Drawn, one_at_a_time};
use disccraft_menu::subtitle::{Cue, CueBitmap, CueStyle, cue_shows, render_any_cue};
use disccraft_project::{SubtitleColorSet, SubtitleGroup, Tick};

/// The most subtitles drawn for one picture. Subtitles that each run into the next one could make the chain as long as
/// the track.
const MOST_DRAWN: usize = 24;

/// The colours of a drawn subtitle's three pixel values (letters, stroke, anti-alias) as red, green, blue and alpha.
pub type CueColors = [[u8; 4]; 3];

/// Which of the subtitles that appear and go at `times` decide the picture at `at`, in time order; none when no
/// subtitle is shown then.
#[must_use]
pub fn cues_drawn_at(times: &[(Tick, Tick)], at: Tick) -> Vec<usize> {
    let mut begun: Vec<(Tick, Tick, usize)> = times
        .iter()
        .enumerate()
        .filter(|(_, (start, end))| *start <= at && end > start)
        .map(|(index, (start, end))| (*start, *end, index))
        .collect();
    begun.sort_by_key(|(start, _, _)| *start);
    // Back from the latest: one that was still there at the moment, or when a later one of these appeared.
    let mut needed = Vec::new();
    let mut since = at;
    for (start, end, index) in begun.into_iter().rev() {
        if end > since && needed.len() < MOST_DRAWN {
            since = start;
            needed.push(index);
        }
    }
    needed.reverse();
    needed
}

/// The picture a subtitle track of `cues` has on the disc at `at`, for a frame of `size` pixels: where it stands in
/// the frame, its pixel values, and their colours in `colors` (subtitles without a colour group of their own are in
/// `group`, counted from 0). `None` when nothing is shown then.
///
/// # Errors
///
/// When a subtitle cannot be drawn.
pub fn subtitle_picture(
    cues: &[Cue],
    at: Tick,
    (colors, group): (&SubtitleColorSet, u8),
    size: (u16, u16),
) -> Result<Option<(CueBitmap, CueColors)>, DvdError> {
    let times: Vec<(Tick, Tick)> = cues.iter().map(|cue| (cue.start, cue.end)).collect();
    let drawn = cues_drawn_at(&times, at)
        .into_iter()
        .filter_map(|index| cues.get(index))
        .filter(|cue| cue_shows(cue))
        .map(|cue| draw(cue, (colors, group), size))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(one_at_a_time(drawn, size.1)
        .into_iter()
        .find(|picture| picture.start <= at && at < picture.end)
        .map(|picture| (picture.bitmap, picture.look)))
}

/// One subtitle drawn for a frame of `size` pixels, with its own colour group, stroke and place where it has them,
/// else the track's.
pub(crate) fn draw(
    cue: &Cue,
    (colors, group): (&SubtitleColorSet, u8),
    (width, height): (u16, u16),
) -> Result<Drawn<CueColors>, DvdError> {
    let style = CueStyle {
        outline: cue.look.outline(),
        vertical: cue.look.vertical(),
        horizontal: cue.look.justify.unwrap_or_default(),
    };
    let bitmap = render_any_cue(cue, width, height, style)
        .map_err(|e| DvdError::Invalid(format!("subtitle: {e}")))?;
    Ok(Drawn {
        start: cue.start,
        end: cue.end,
        bitmap,
        fixed: cue.image.is_some(),
        look: cue_colors(colors.group(cue.look.group.unwrap_or(group))),
        runs_on: false,
    })
}

/// A colour group as the red, green, blue and alpha of the letters, the stroke and the anti-alias colour.
pub(crate) fn cue_colors(group: SubtitleGroup) -> CueColors {
    let rgba = |color: disccraft_project::SubtitleColor| {
        let alpha = (u16::from(color.opacity.min(100)) * 255 + 50) / 100;
        let [r, g, b] = color.rgb;
        [r, g, b, u8::try_from(alpha).unwrap_or(255)]
    };
    [
        rgba(group.fill),
        rgba(group.stroke),
        rgba(group.antialias_color()),
    ]
}

#[cfg(test)]
mod tests {
    use super::{MOST_DRAWN, cues_drawn_at, draw, subtitle_picture};
    use crate::cue_layout::one_at_a_time;
    use disccraft_menu::subtitle::Cue;
    use disccraft_project::{CueLook, SubtitleColorSet, Tick};

    /// Tenths of a second.
    fn tenths(at: i64) -> Tick {
        Tick(at * 25_401_600_000)
    }

    fn times(list: &[(i64, i64)]) -> Vec<(Tick, Tick)> {
        list.iter()
            .map(|(start, end)| (tenths(*start), tenths(*end)))
            .collect()
    }

    #[test]
    fn only_the_subtitles_that_decide_the_picture_are_drawn() {
        // A sign over the whole film, and lines that follow one another.
        let film = times(&[(0, 1000), (10, 20), (30, 60), (50, 80), (70, 90), (95, 99)]);
        assert_eq!(cues_drawn_at(&film, tenths(15)), [0, 1]);
        assert_eq!(cues_drawn_at(&film, tenths(25)), [0]);
        // The line of 7 s appeared beside that of 5 s, which had moved clear of that of 3 s.
        assert_eq!(cues_drawn_at(&film, tenths(85)), [0, 2, 3, 4]);
        assert_eq!(cues_drawn_at(&film, tenths(95)), [0, 5]);
        assert!(cues_drawn_at(&film[1..], tenths(25)).is_empty());
        // The first moment is in, the last is not; a subtitle of no length is never shown.
        let one = times(&[(10, 20), (12, 12)]);
        assert_eq!(cues_drawn_at(&one, tenths(10)), [0]);
        assert_eq!(cues_drawn_at(&one, tenths(12)), [0]);
        assert!(cues_drawn_at(&one, tenths(20)).is_empty());
        // Out of order in the file, and a chain without an end.
        assert_eq!(
            cues_drawn_at(&times(&[(30, 50), (10, 40)]), tenths(35)),
            [1, 0]
        );
        let chain: Vec<(i64, i64)> = (0..500).map(|n| (n * 10, n * 10 + 15)).collect();
        assert_eq!(
            cues_drawn_at(&times(&chain), tenths(4_992)).len(),
            MOST_DRAWN
        );
    }

    #[test]
    fn the_picture_of_a_moment_is_the_discs() {
        let line = |start: i64, end: i64, text: &str| Cue {
            start: tenths(start),
            end: tenths(end),
            text: text.to_owned(),
            look: CueLook::default(),
            image: None,
        };
        let cues = [
            line(0, 200, "EXIT"),
            line(
                10,
                40,
                "A line much longer than the title-safe area is broken into two lines on the disc, and here",
            ),
            line(30, 60, "Two at once"),
            line(37, 80, "Three at once"),
            line(78, 90, "Right after"),
            line(100, 110, "\u{200b}"),
        ];
        let mut colors = SubtitleColorSet::default();
        colors.groups[1].fill.rgb = [1, 2, 3];
        for size in [(720, 480), (1920, 1080)] {
            let whole = cues
                .iter()
                .filter(|cue| disccraft_menu::subtitle::cue_shows(cue))
                .map(|cue| draw(cue, (&colors, 1), size).unwrap())
                .collect();
            let disc = one_at_a_time(whole, size.1);
            let mut seen = 0;
            for at in (0..=210).step_by(5).map(tenths) {
                let picture = subtitle_picture(&cues, at, (&colors, 1), size).unwrap();
                let there = disc
                    .iter()
                    .find(|picture| picture.start <= at && at < picture.end)
                    .map(|picture| (picture.bitmap.clone(), picture.look));
                assert_eq!(picture, there, "{at:?} of {size:?}");
                seen += usize::from(picture.is_some());
            }
            assert_eq!(seen, 40, "shown up to 20 s");
            let (bitmap, look) = subtitle_picture(&cues, tenths(20), (&colors, 1), size)
                .unwrap()
                .unwrap();
            assert_eq!(look[0], [1, 2, 3, 255]);
            assert!(bitmap.width <= size.0 / 100 * 82 && bitmap.height > size.1 / 10);
        }
        let blank = subtitle_picture(&cues[5..], tenths(105), (&colors, 0), (720, 480)).unwrap();
        assert!(blank.is_none());
    }
}
