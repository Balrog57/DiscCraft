//! M6.847: whether a file has its pictures shown turned: an MP4 or QuickTime file by its track's matrix (a phone held
//! upright), a Matroska file by its track's projection (RFC 9559: `ProjectionPoseRoll`, degrees
//! counter-clockwise). The media reader turns them a quarter, a half or three quarters; mirrored pictures, and those
//! turned by another angle, it shows as they are coded. M6.959: mirrored ones ([`Mirror`]) are mirrored behind it
//! ([`crate::mirrored`]).

use std::fs;
use std::path::Path;

use craft_media::ReadSeekSource;
use craft_media::isobmff::{self, TrackKind};
use craft_media::matroska::{self, OpenOptions, VideoInfo, open_with};

/// Whether the pictures of the video of `path` are shown turned a quarter, a half or three quarters, or (M6.959)
/// mirrored: coded as they are on a disc, they would lie on their side, stand on their head or be the wrong way round.
/// Read from the file's header; false for another kind of file and one that cannot be read.
#[must_use]
pub fn is_turned(path: &Path) -> bool {
    match mp4_matrix(path) {
        Some(matrix) => matrix_turns(&matrix) || matrix_mirrors(&matrix).is_some(),
        None => matroska_video(path)
            .is_some_and(|video| quarters_of(&video) != 0 || mirror_in(&video).is_some()),
    }
}

/// M6.959: how pictures are shown mirrored, from how they are coded (as the media reader shows them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mirror {
    /// Left and right change places.
    Across,
    /// Top and bottom change places.
    Down,
    /// Along the diagonal from the upper left corner: the top line becomes the left column.
    Diagonal,
    /// Along the other diagonal: the top line becomes the right column, its left end at the bottom.
    OtherDiagonal,
}

impl Mirror {
    /// Whether the pictures are as wide as they are coded high.
    pub(crate) fn swaps_sides(self) -> bool {
        matches!(self, Self::Diagonal | Self::OtherDiagonal)
    }
}

/// M6.959: how the pictures of the video of `path` are mirrored; `None` when they are not, and for a file of another
/// kind.
pub(crate) fn mirror_of(path: &Path) -> Option<Mirror> {
    match mp4_matrix(path) {
        Some(matrix) => matrix_mirrors(&matrix),
        None => mirror_in(&matroska_video(path)?),
    }
}

/// M6.959: whether the pictures of the video of `path` are shown mirrored along a diagonal: as wide as they are coded
/// high.
pub(crate) fn is_mirrored_on_its_side(path: &Path) -> bool {
    is_mirrored(path) && mirror_of(path).is_some_and(Mirror::swaps_sides)
}

/// M6.959: whether the pictures of the video of `path` are shown mirrored (a phone's front camera may say so): they had
/// been shown, and converted, as they are coded (the conversions' caches make those again). Remembered with the file's
/// other facts: it is asked for each picture of a timeline.
#[must_use]
pub fn is_mirrored(path: &Path) -> bool {
    const FACT: &str = "mirrored";
    if let Some(known) = crate::media_cache::fact(FACT, path) {
        return known == "1";
    }
    let mirrored = mirror_of(path).is_some();
    crate::media_cache::remember(FACT, path, if mirrored { "1" } else { "0" });
    mirrored
}

/// Whether the graphics card made the pictures of the Matroska file `path` as they are coded before M6.847: those turned
/// a half, and square ones turned a quarter. (The others it left to the processor, being of another size than they are
/// shown in.)
#[must_use]
pub fn card_left_it_unturned(path: &Path) -> bool {
    matroska_video(path).is_some_and(|video| match quarters_of(&video) {
        0 => false,
        2 => true,
        _ => video.pixel_width == video.pixel_height,
    })
}

/// Whether the pictures of the Matroska file `path` are shown turned a quarter either way: as wide as they are coded
/// high.
pub(crate) fn matroska_is_on_its_side(path: &Path) -> bool {
    matroska_video(path).is_some_and(|video| quarters_of(&video) % 2 == 1)
}

/// The matrix the video of an MP4 or QuickTime file is shown by; `None` for a file that is not one with video.
fn mp4_matrix(path: &Path) -> Option<[i32; 9]> {
    let source = ReadSeekSource::new(fs::File::open(path).ok()?).ok()?;
    let file = isobmff::open(&source).ok()?;
    let track = file.track_of_kind(TrackKind::Video)?;
    Some(file.tracks.get(track)?.matrix)
}

/// What the Matroska file `path` says of its video, from its header.
fn matroska_video(path: &Path) -> Option<VideoInfo> {
    let source = ReadSeekSource::new(fs::File::open(path).ok()?).ok()?;
    let options = OpenOptions {
        index: false,
        verify_crc: false,
        index_limit: None,
    };
    let file = open_with(source, &options).ok()?;
    let track = file.track_of_kind(matroska::TrackKind::Video)?;
    file.tracks.get(track)?.video.clone()
}

/// How many quarters counter-clockwise the pictures of a Matroska video track are shown turned (0 to 3); 0 for an
/// angle between them.
pub(crate) fn quarters_of(video: &VideoInfo) -> u8 {
    video
        .projection
        .as_ref()
        .map_or(0, |projection| quarters_of_roll(projection.roll))
}

/// M6.959: how the pictures of a Matroska video track are mirrored: RFC 9559 5.1.4.1.28.44 turns them half a turn about
/// the axis that points up (`ProjectionPoseYaw`), which mirrors them left to right, and then by the roll (which the media
/// reader leaves out beside a yaw).
pub(crate) fn mirror_in(video: &VideoInfo) -> Option<Mirror> {
    let yaw = video.projection.as_ref()?.yaw;
    let half = (yaw.rem_euclid(360.0) - 180.0).abs() < 1e-6;
    half.then(|| match quarters_of(video) {
        1 => Mirror::Diagonal,
        2 => Mirror::Down,
        3 => Mirror::OtherDiagonal,
        _ => Mirror::Across,
    })
}

fn quarters_of_roll(roll: f64) -> u8 {
    // (Not a number, or infinite: no angle is near it.)
    let angle = roll.rem_euclid(360.0);
    [(1, 90.0), (2, 180.0), (3, 270.0)]
        .into_iter()
        .find(|(_, quarter)| (angle - quarter).abs() < 1e-6)
        .map_or(0, |(quarters, _)| quarters)
}

/// Whether a track header's matrix (ISO/IEC 14496-12 `tkhd`: a, b, u, c, d, v, x, y, w) turns the pictures a quarter, a
/// half or three quarters, at any scale and as near as a writer rounds it: not a mirror, nor an angle between them.
fn matrix_turns(matrix: &[i32; 9]) -> bool {
    let [a, b, _, c, d, ..] = matrix.map(i64::from);
    (far([b, c], [a, d]) && (b < 0) != (c < 0)) || (far([a, d], [b, c]) && a < 0 && d < 0)
}

/// M6.959: how a track header's matrix mirrors the pictures (a point x, y is shown at a x + c y, b x + d y).
fn matrix_mirrors(matrix: &[i32; 9]) -> Option<Mirror> {
    let [a, b, _, c, d, ..] = matrix.map(i64::from);
    if far([a, d], [b, c]) && (a < 0) != (d < 0) {
        Some(if a < 0 { Mirror::Across } else { Mirror::Down })
    } else if far([b, c], [a, d]) && (b < 0) == (c < 0) {
        Some(if b < 0 {
            Mirror::OtherDiagonal
        } else {
            Mirror::Diagonal
        })
    } else {
        None
    }
}

/// Whether the two of `small` are next to nothing beside each of the two of `large`.
fn far(large: [i64; 2], small: [i64; 2]) -> bool {
    let least = large.map(i64::abs).into_iter().min().unwrap_or(0);
    let most = small.map(i64::abs).into_iter().max().unwrap_or(0);
    least > most.saturating_mul(64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_is_told_from_a_mirror_and_a_scale() {
        const ONE: i32 = 0x0001_0000;
        let of = |a, b, c, d| [a, b, 0, c, d, 0, 0, 0, 0x4000_0000];
        for turned in [
            of(0, ONE, -ONE, 0),
            of(0, -ONE, ONE, 0),
            of(-ONE, 0, 0, -ONE),
            // Twice as large, and rounded.
            of(0, 2 * ONE, -2 * ONE, 0),
            of(0, ONE - 1, 1 - ONE, 0),
            of(-ONE, 3, -3, -ONE),
        ] {
            assert!(matrix_turns(&turned), "{turned:?}");
            assert_eq!(matrix_mirrors(&turned), None, "{turned:?}");
        }
        for (mirrored, mirror) in [
            (of(-ONE, 0, 0, ONE), Mirror::Across),
            (of(ONE, 0, 0, -ONE), Mirror::Down),
            (of(0, ONE, ONE, 0), Mirror::Diagonal),
            (of(0, -ONE, -ONE, 0), Mirror::OtherDiagonal),
            // Half as large, and rounded.
            (of(-ONE / 2, 1, -1, ONE / 2), Mirror::Across),
        ] {
            assert!(!matrix_turns(&mirrored), "{mirrored:?}");
            assert_eq!(matrix_mirrors(&mirrored), Some(mirror), "{mirrored:?}");
        }
        for coded in [
            of(ONE, 0, 0, ONE),
            of(2 * ONE, 0, 0, ONE),
            // An eighth of a turn, and nothing at all.
            of(46_341, 46_341, -46_341, 46_341),
            of(0, 0, 0, 0),
            of(i32::MIN, i32::MIN, i32::MIN, i32::MIN),
            of(0, ONE, 0, 0),
        ] {
            assert!(!matrix_turns(&coded), "{coded:?}");
            assert_eq!(matrix_mirrors(&coded), None, "{coded:?}");
        }
    }

    #[test]
    fn a_roll_is_so_many_quarters() {
        for (roll, quarters) in [
            (0.0, 0),
            (90.0, 1),
            (180.0, 2),
            (270.0, 3),
            (-90.0, 3),
            (450.0, 1),
            (360.0, 0),
            (45.0, 0),
            (89.9, 0),
            (1e300, 0),
            (f64::NAN, 0),
            (f64::INFINITY, 0),
        ] {
            assert_eq!(quarters_of_roll(roll), quarters, "{roll}");
        }
    }

    #[test]
    fn another_file_is_not_turned() {
        let dir = disccraft_test_support::TempDir::new("turned").unwrap();
        let path = dir.path().join("a.mkv");
        assert!(!is_turned(&path));
        for bytes in [
            &b""[..],
            &[0x1A, 0x45, 0xDF, 0xA3],
            b"\0\0\0\x08moov",
            &[0xFF; 64],
        ] {
            fs::write(&path, bytes).unwrap();
            assert!(!is_turned(&path) && !card_left_it_unturned(&path) && !is_mirrored(&path));
        }
    }
}
