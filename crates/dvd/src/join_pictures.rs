//! M6.832: several files of a disc's own subtitle pictures (all `.sup`, or all VobSub) as one, each at a time of its
//! own: the subtitles inside the video files of a timeline's clips as one subtitle track, which is one file.

use std::path::Path;

use disccraft_project::Tick;

use crate::DvdError;
use crate::source::{SubtitleFile, subtitle_file};

/// Ticks in 1/90000 second, and in a millisecond (the units of the two formats' times).
const TICKS_90K: i64 = 2_822_400;
const TICKS_MS: i64 = 254_016_000;

/// A file to join: its subtitles that begin before `length` of its own time, shown `start` later.
#[derive(Debug, Clone, Copy)]
pub struct PicturePart<'a> {
    /// A `.sup`, or the `.idx` of a VobSub.
    pub file: &'a Path,
    /// Where its time 0 is in the joined file (whole milliseconds).
    pub start: Tick,
    /// How much of its time is taken.
    pub length: Tick,
}

/// Writes the subtitles of `parts`, in their order, as the one file `out` of the same kind (with its `.sub` for an
/// `.idx`). The pictures stay as they are; VobSubs of other frame sizes are drawn anew in the first one's, and those
/// of other colours share one table of 16 (the nearest of them when there are more).
///
/// # Errors
///
/// When a file cannot be read or is of another kind, or the joined one would be longer than its format can say.
pub fn join_pictures(parts: &[PicturePart<'_>], out: &Path) -> Result<(), DvdError> {
    let kind = subtitle_file(out);
    if kind == SubtitleFile::Text || parts.iter().any(|part| subtitle_file(part.file) != kind) {
        return Err(DvdError::Invalid(
            "only subtitle pictures of one kind can be joined".to_owned(),
        ));
    }
    if kind == SubtitleFile::VobSub {
        join_vobsubs(parts, out)
    } else {
        write(out, &joined_sup(parts)?)
    }
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), DvdError> {
    std::fs::write(path, bytes).map_err(|error| crate::io_error(path, error))
}

/// The display sets of `parts` as one `.sup`.
fn joined_sup(parts: &[PicturePart<'_>]) -> Result<Vec<u8>, DvdError> {
    /// A presentation composition: the first segment of a display set.
    const PCS: u8 = 0x16;
    let mut joined = Vec::new();
    for part in parts {
        let (start, length) = (part.start.0 / TICKS_90K, part.length.0 / TICKS_90K);
        let mut inside = true;
        for segment in crate::sup::read_sup(part.file)? {
            if segment.data.first() == Some(&PCS) {
                inside = segment.pts < length;
            }
            if !inside {
                continue;
            }
            joined.extend_from_slice(b"PG");
            for time in [segment.pts, segment.dts] {
                // The file's times have 32 bits: 13 hours.
                let time = u32::try_from(time.saturating_add(start)).map_err(|_| {
                    DvdError::Invalid("the clips are too long together for a .sup".to_owned())
                })?;
                joined.extend_from_slice(&time.to_be_bytes());
            }
            joined.extend_from_slice(&segment.data);
        }
    }
    Ok(joined)
}

/// The subpicture units of `parts` as one VobSub.
fn join_vobsubs(parts: &[PicturePart<'_>], out: &Path) -> Result<(), DvdError> {
    let mut read = Vec::with_capacity(parts.len());
    for part in parts {
        read.push(crate::vobsub::read_vobsub(part.file, 0)?);
    }
    let size = read.iter().find_map(|one| one.size).unwrap_or((720, 480));
    let palette = read.first().map_or([[0; 3]; 16], |one| one.palette);
    let same_colours = read.iter().all(|one| one.palette == palette);
    let mut colours = crate::vobsub::PaletteBuilder::new([0; 16], [false; 3]);
    let mut units: Vec<(f64, Vec<u8>)> = Vec::new();
    for (part, one) in parts.iter().zip(&mut read) {
        crate::vobsub::units_for_dvd(one, size);
        let (start, length) = (part.start.0 / TICKS_MS, part.length.0 / TICKS_MS);
        for (ms, unit) in one.units.iter_mut().filter(|(ms, _)| *ms < length) {
            if !same_colours {
                colours.remap(unit, &one.palette);
            }
            // `as`: milliseconds of hours are exact.
            let seconds = ms.saturating_add(start) as f64 / 1000.0;
            units.push((seconds, std::mem::take(unit)));
        }
    }
    let palette = if same_colours { palette } else { colours.rgb() };
    let colours: Vec<String> = palette
        .iter()
        .map(|[r, g, b]| format!("{r:02x}{g:02x}{b:02x}"))
        .collect();
    let header = format!(
        "size: {}x{}\npalette: {}\n",
        size.0,
        size.1,
        colours.join(", ")
    );
    let language = read.iter().find_map(|one| one.language);
    let language = language.map(|code| code.map(char::from).iter().collect::<String>());
    let (idx, sub) = disccraft_transcode::vobsub_files(&header, language.as_deref(), &units);
    write(&out.with_extension("sub"), &sub)?;
    write(out, idx.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::{PicturePart, join_pictures};
    use disccraft_project::{AssetId, DiscKind, SubtitleTrack, Tick};
    use disccraft_test_support::TempDir;
    use std::path::{Path, PathBuf};

    const SECOND: i64 = 254_016_000_000;

    /// A VobSub of `lines` lines whose units at `seconds` show one second in `colour`.
    fn vobsub(dir: &Path, name: &str, lines: u16, colour: &str, seconds: &[f64]) -> PathBuf {
        let unit = disccraft_spu::encode_spu(
            &disccraft_spu::Bitmap {
                width: 80,
                height: 20,
                pixels: vec![1; 1600],
            },
            &disccraft_spu::SpuParams {
                x: 320,
                y: 400,
                colors: [0, 1, 0, 0],
                alpha: [0, 15, 0, 0],
                forced: false,
                stop_delay: Some(disccraft_spu::spu_delay_from_90k(90_000)),
            },
        )
        .unwrap();
        let black = ", 000000".repeat(14);
        let header = format!("size: 720x{lines}\npalette: 000000, {colour}{black}\n");
        let units: Vec<(f64, Vec<u8>)> = seconds.iter().map(|at| (*at, unit.clone())).collect();
        let (idx, sub) = disccraft_transcode::vobsub_files(&header, Some("en"), &units);
        let path = dir.join(name);
        std::fs::write(&path, idx).unwrap();
        std::fs::write(path.with_extension("sub"), sub).unwrap();
        path
    }

    /// The same as a `.sup` of a Blu-ray.
    fn sup(dir: &Path, name: &str, vobsub: &Path) -> PathBuf {
        let track = whole();
        let mut file = Vec::new();
        for segment in crate::vobsub::vobsub_as_pgs(vobsub, (1920, 1080), &track).unwrap() {
            file.extend_from_slice(b"PG");
            file.extend_from_slice(&u32::try_from(segment.pts).unwrap().to_be_bytes());
            file.extend_from_slice(&u32::try_from(segment.dts).unwrap().to_be_bytes());
            file.extend_from_slice(&segment.data);
        }
        let path = dir.join(name);
        std::fs::write(&path, file).unwrap();
        path
    }

    fn whole() -> SubtitleTrack {
        SubtitleTrack {
            stream: 0,
            asset: AssetId(1),
            language: String::new(),
            group: 0,
            spans: Vec::new(),
        }
    }

    /// What is shown in the middle of each of the first twelve half seconds: a letter for the colour.
    fn shown(path: &Path, kind: DiscKind, frame: (u16, u16)) -> String {
        let track = crate::PictureTrack::read(path, kind, frame, &whole()).unwrap();
        (0..12)
            .map(|half| {
                let at = Tick(half * SECOND / 2 + SECOND / 4);
                let Some(picture) = track.shown_at(at).and_then(|found| track.picture(found))
                else {
                    return '-';
                };
                let [r, g, b, alpha] = picture.rgba[picture.rgba.len() / 2];
                assert!(alpha > 250, "{alpha}");
                match (r > 200, g > 200, b > 200) {
                    (true, true, true) => 'w',
                    (true, false, false) => 'r',
                    (false, true, false) => 'g',
                    _ => '?',
                }
            })
            .collect()
    }

    #[test]
    fn files_of_several_clips_become_one() {
        let dir = TempDir::new("join-pictures").unwrap();
        let dir = dir.path();
        // Three seconds of the first (what starts later is left out), two of the second, then the first again.
        let white = vobsub(dir, "white.idx", 480, "ffffff", &[0.5, 2.0, 3.5]);
        let red = vobsub(dir, "red.idx", 576, "ff0000", &[0.0]);
        let part = |file, start: i64, length: i64| PicturePart {
            file,
            start: Tick(start * SECOND),
            length: Tick(length * SECOND),
        };
        let parts = [part(&white, 0, 3), part(&red, 3, 2), part(&white, 5, 1)];
        let joined = dir.join("joined.idx");
        join_pictures(&parts, &joined).unwrap();
        assert_eq!(shown(&joined, DiscKind::Dvd, (720, 480)), "-ww-wwrr---w");
        let read = crate::vobsub::read_vobsub(&joined, 0).unwrap();
        assert_eq!((read.size, read.language), (Some((720, 480)), Some(*b"en")));
        // The PAL one is where it stands in an NTSC frame.
        let lines: Vec<u16> = read
            .units
            .iter()
            .map(|(_, unit)| disccraft_spu::decode_spu(unit).unwrap().params.y)
            .collect();
        assert_eq!(lines, [400, 400, 333, 400]);

        // Files of one palette and size: the units are the same bytes.
        let green = vobsub(dir, "green.idx", 480, "00ff00", &[1.0, 4.0]);
        join_pictures(&[part(&green, 0, 2), part(&green, 2, 5)], &joined).unwrap();
        let own = crate::vobsub::read_vobsub(&green, 0).unwrap();
        let read = crate::vobsub::read_vobsub(&joined, 0).unwrap();
        assert_eq!(read.palette, own.palette);
        let units: Vec<(i64, &Vec<u8>)> = read.units.iter().map(|(ms, unit)| (*ms, unit)).collect();
        let unit = &own.units[0].1;
        assert_eq!(units, [(1000, unit), (3000, unit), (6000, unit)]);

        // The same three as `.sup`.
        let (white, red) = (sup(dir, "white.sup", &white), sup(dir, "red.sup", &red));
        let parts = [part(&white, 0, 3), part(&red, 3, 2), part(&white, 5, 1)];
        let joined = dir.join("joined.sup");
        join_pictures(&parts, &joined).unwrap();
        assert_eq!(
            shown(&joined, DiscKind::BluRay, (1920, 1080)),
            "-ww-wwrr---w"
        );

        // Not of one kind; past the 13 hours that a `.sup` can say.
        assert!(join_pictures(&[part(&green, 0, 2)], &joined).is_err());
        assert!(join_pictures(&[part(&white, 50_000, 2)], &joined).is_err());
    }
}
