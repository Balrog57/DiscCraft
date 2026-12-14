//! The layer break of a dual-layer DVD image (DVD-9): chosen by the build (自動) or set in the project (手動),
//! checked against the image, and read back from it (the title, cell and time of the video at the break).

use crate::{LAYER0_MAX_SECTORS, SINGLE_LAYER_SECTORS, choose_layer_break};
use disccraft_dvd::DvdBuildReport;
use disccraft_project::{Capacity, DiscKind, Project, VideoStandard};
use disccraft_udf::image::{DvdLayout, ImageFile, dvd_iso_layout};
use disccraft_udf::tree::TreeContent;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub use disccraft_project::{LayerBreak, LayerBreakPlace};

/// 90 kHz ticks of one frame at the disc's rate.
#[must_use]
pub fn frame_90k(standard: VideoStandard) -> u64 {
    match standard {
        VideoStandard::Ntsc => 3_003,
        VideoStandard::Pal => 3_600,
    }
}

/// The video files of a DVD image before it is written, and where each goes in it (M6.1010). The layer break is settled
/// on these: written first and looked at then, an image whose break was not at the start of an ECC block (15 of 16) was
/// written a second time, all of its 8 GB.
pub(crate) struct Placed<'a> {
    files: &'a [ImageFile],
    layout: DvdLayout,
}

impl<'a> Placed<'a> {
    /// `files` with `before[n]` unused sectors before file `n`, and the disc's other content `rom`, as
    /// [`crate::write_dvd_files`] writes them.
    pub(crate) fn new(
        files: &'a [ImageFile],
        before: &[u32],
        rom: &TreeContent,
    ) -> Result<Self, String> {
        let layout = dvd_iso_layout(files, before, rom).map_err(|e| format!("ISO: {e}"))?;
        Ok(Self { files, layout })
    }

    /// The image's sectors.
    pub(crate) fn sectors(&self) -> u32 {
        self.layout.sectors
    }

    /// The image sector of `VTS_xx_1.VOB`.
    fn vob_sector(&self, vts: u8) -> Result<u32, String> {
        let vob = format!("VTS_{vts:02}_1.VOB");
        self.files
            .iter()
            .zip(&self.layout.starts)
            .find(|(file, _)| file.name == vob)
            .map(|(_, sector)| *sector)
            .ok_or_else(|| format!("the image has no VIDEO_TS/{vob}"))
    }

    /// Image sector `sector`, read from the video file that goes there.
    fn read_sector(&self, sector: u32) -> Result<[u8; 2048], String> {
        // The file that starts last before it (an empty one starts where the next does).
        let (file, start) = self
            .files
            .iter()
            .zip(&self.layout.starts)
            .filter(|(_, start)| **start <= sector)
            .max_by_key(|(_, start)| **start)
            .ok_or_else(|| format!("sector {sector} of the image is before its video files"))?;
        let mut data = [0u8; 2048];
        std::fs::File::open(&file.source)
            .and_then(|mut opened| {
                opened.seek(SeekFrom::Start(u64::from(sector - start) * 2048))?;
                opened.read_exact(&mut data)
            })
            .map_err(|e| format!("{}: sector {sector}: {e}", file.source.display()))?;
        Ok(data)
    }
}

/// Where the image breaks: the project's manual break when it sets one for a dual-layer disc (checked: layer 0
/// at least as large as layer 1 and no larger than a layer holds), else the build's choice when the image needs two
/// layers, else none.
pub(crate) fn layer_break(
    project: &Project,
    dvd: &DvdBuildReport,
    image: &Placed<'_>,
) -> Result<Option<LayerBreak>, String> {
    let video_ts = dvd.video_ts.as_path();
    let total_sectors = image.sectors();
    let manual = manual_target(project, dvd)?;
    let sector = match manual {
        Some((vts, cell, requested)) => {
            let sector = cell_sector(image, video_ts, vts, cell)?;
            check_manual(project, sector, total_sectors, requested)?;
            sector
        }
        None if total_sectors > SINGLE_LAYER_SECTORS => {
            let starts = image_cell_starts(image, video_ts)?;
            choose_layer_break(total_sectors, &starts).ok_or_else(|| {
                "the image needs a dual-layer disc but no cell boundary fits the layer break (add chapters near the middle)".to_string()
            })?
        }
        None => return Ok(None),
    };
    Ok(Some(LayerBreak {
        sector,
        total_sectors,
        manual: manual.is_some(),
        place: describe(image, video_ts, sector, dvd)?,
        requested_90k: manual.map(|(_, _, requested)| requested),
    }))
}

/// Writes `note` (`<name>.layerbreak.txt` next to the image) for the break `found` of an image written.
pub(crate) fn write_note(
    note: &Path,
    found: &LayerBreak,
    standard: VideoStandard,
) -> Result<(), String> {
    std::fs::write(note, note_text(found, standard)).map_err(|e| format!("{}: {e}", note.display()))
}

/// Moves the title sets from `from_vts` on `sectors` later in `VIDEO_TS.IFO` and `VIDEO_TS.BUP`, for a gap left before
/// that title set in the image.
pub(crate) fn shift_title_sets(video_ts: &Path, from_vts: u8, sectors: u32) -> Result<(), String> {
    edit_title_set_starts(video_ts, |vts, start| {
        if vts < from_vts {
            Some(start)
        } else {
            start.checked_add(sectors)
        }
    })
}

/// Writes where the title sets `starts` are into `VIDEO_TS.IFO` and `VIDEO_TS.BUP` (M6.900).
pub(crate) fn set_title_set_starts(video_ts: &Path, starts: &[(u8, u32)]) -> Result<(), String> {
    edit_title_set_starts(video_ts, |vts, start| {
        let moved = starts.iter().find(|(set, _)| *set == vts);
        Some(moved.map_or(start, |(_, start)| *start))
    })
}

/// Changes the title sets' start sectors in `VIDEO_TS.IFO` and `VIDEO_TS.BUP` to what `edit` makes of a title set and
/// its start: in the title search pointer table (VMGI_MAT 0x0C4 gives its sector; each 12-byte entry has its title set
/// at 6 and the set's start at 8).
fn edit_title_set_starts(
    video_ts: &Path,
    edit: impl Fn(u8, u32) -> Option<u32>,
) -> Result<(), String> {
    for name in ["VIDEO_TS.IFO", "VIDEO_TS.BUP"] {
        let path = video_ts.join(name);
        let mut data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let bad = || format!("{}: no title search pointer table", path.display());
        let u32_at = |data: &[u8], at: usize| -> Option<u32> {
            Some(u32::from_be_bytes(
                data.get(at..at.checked_add(4)?)?.try_into().ok()?,
            ))
        };
        let table = u32_at(&data, 0x0C4)
            .and_then(|sector| usize::try_from(sector).ok()?.checked_mul(2048))
            .ok_or_else(bad)?;
        let count = data
            .get(table..table.saturating_add(2))
            .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
            .ok_or_else(bad)?;
        for index in 0..usize::from(count) {
            let entry = index
                .checked_mul(12)
                .and_then(|offset| table.checked_add(8)?.checked_add(offset))
                .ok_or_else(bad)?;
            let vts = data.get(entry.saturating_add(6)).copied().ok_or_else(bad)?;
            let at = entry.saturating_add(8);
            let start = u32_at(&data, at)
                .and_then(|start| edit(vts, start))
                .ok_or_else(bad)?;
            data.get_mut(at..at.saturating_add(4))
                .ok_or_else(bad)?
                .copy_from_slice(&start.to_be_bytes());
        }
        std::fs::write(&path, &data).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// The manual break's title set, cell and the time asked for (90 kHz, at its frame), when the project sets one
/// for a dual-layer DVD.
fn manual_target(project: &Project, dvd: &DvdBuildReport) -> Result<Option<(u8, u8, u64)>, String> {
    let Some(point) = project.settings.layer_break else {
        return Ok(None);
    };
    if project.settings.kind != DiscKind::Dvd || project.settings.capacity != Capacity::Dvd9 {
        return Ok(None);
    }
    let (_, requested) = disccraft_dvd::frame_of(point.time.0, project.settings.standard);
    dvd.titles
        .iter()
        .find_map(|title| Some((title.vts, title.layer_break_cell?, requested)))
        .map(Some)
        .ok_or_else(|| {
            format!(
                "the layer break's timeline {} is not a title of the disc",
                point.timeline.0
            )
        })
}

/// A manual break must leave layer 0 at least as large as layer 1 and fit in layer 0.
fn check_manual(
    project: &Project,
    sector: u32,
    total_sectors: u32,
    requested_90k: u64,
) -> Result<(), String> {
    let at = time_text(requested_90k, project.settings.standard);
    let half = total_sectors.div_ceil(2);
    if sector < half {
        return Err(format!(
            "the layer break at {at} falls at sector {sector}, before the middle of the image ({half} of {total_sectors} sectors): layer 0 must be at least as large as layer 1, so move it later"
        ));
    }
    if sector > LAYER0_MAX_SECTORS {
        return Err(format!(
            "the layer break at {at} falls at sector {sector}, past the end of layer 0 ({LAYER0_MAX_SECTORS} sectors), so move it earlier"
        ));
    }
    Ok(())
}

/// The image sector where cell `cell` (1-based) of title set `vts`'s title program chain starts.
fn cell_sector(image: &Placed<'_>, video_ts: &Path, vts: u8, cell: u8) -> Result<u32, String> {
    let vob = image.vob_sector(vts)?;
    let vtsi = read_vtsi(video_ts, vts)?;
    let index = usize::from(cell).saturating_sub(1);
    let first = vtsi
        .pgcs
        .first()
        .and_then(|pgc| pgc.cells.get(index))
        .map(|cell| cell.first_sector)
        .ok_or_else(|| format!("title set {vts} has no cell {cell}"))?;
    Ok(vob.saturating_add(first))
}

/// The title, cell and time of the video at image sector `sector`, when a title's cell starts there.
fn describe(
    image: &Placed<'_>,
    video_ts: &Path,
    sector: u32,
    dvd: &DvdBuildReport,
) -> Result<Option<LayerBreakPlace>, String> {
    for title in &dvd.titles {
        let Ok(vob) = image.vob_sector(title.vts) else {
            continue;
        };
        let vtsi = read_vtsi(video_ts, title.vts)?;
        let Some(pgc) = vtsi.pgcs.first() else {
            continue;
        };
        let Some(index) = pgc
            .cells
            .iter()
            .position(|cell| vob.saturating_add(cell.first_sector) == sector)
        else {
            continue;
        };
        let first = pgc
            .cells
            .first()
            .map_or(vob, |cell| vob.saturating_add(cell.first_sector));
        let start = nav_start_ptm(image, first)?;
        let at = nav_start_ptm(image, sector)?;
        return Ok(Some(LayerBreakPlace {
            timeline: title.timeline,
            title: title.title,
            vts: title.vts,
            cell: u8::try_from(index.saturating_add(1)).unwrap_or(u8::MAX),
            time_90k: u64::from(at.wrapping_sub(start)),
        }));
    }
    Ok(None)
}

fn read_vtsi(video_ts: &Path, vts: u8) -> Result<disccraft_ifo::Vtsi, String> {
    let ifo = video_ts.join(format!("VTS_{vts:02}_0.IFO"));
    let bytes = std::fs::read(&ifo).map_err(|e| format!("{}: {e}", ifo.display()))?;
    disccraft_ifo::read_vtsi(&bytes).map_err(|e| format!("{}: {e}", ifo.display()))
}

/// The start time (VOBU_S_PTM, 90 kHz) of the VOBU whose navigation pack is image sector `sector`: the pack's
/// presentation control information (PCI) gives it. An error when the sector is no navigation pack.
fn nav_start_ptm(image: &Placed<'_>, sector: u32) -> Result<u32, String> {
    // A pack header (14 bytes) and a system header (24) come before the PCI packet (stream 0xBF, substream 0x00);
    // the PCI's general information starts after its 7 header bytes, and VOBU_S_PTM is 12 bytes into it.
    const PCI_PACKET: usize = 38;
    const S_PTM: usize = PCI_PACKET + 7 + 12;
    let pack = image.read_sector(sector)?;
    let is_nav = pack.get(..4) == Some(&[0, 0, 1, 0xBA])
        && pack.get(PCI_PACKET..PCI_PACKET + 4) == Some(&[0, 0, 1, 0xBF])
        && pack.get(PCI_PACKET + 6) == Some(&0);
    let ptm = pack
        .get(S_PTM..S_PTM + 4)
        .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
        .filter(|_| is_nav)
        .ok_or_else(|| format!("sector {sector} of the image is not a navigation pack"))?;
    Ok(u32::from_be_bytes(ptm))
}

/// Absolute cell start sectors of every title VOBS of an image (from the VTS IFOs and where the files go).
fn image_cell_starts(image: &Placed<'_>, video_ts: &Path) -> Result<Vec<u32>, String> {
    Ok(cell_starts_by_vts(image, video_ts)?
        .into_iter()
        .map(|(_, sector)| sector)
        .collect())
}

/// [`image_cell_starts`], each with its title set (M6.754: a disc folder's image moves the title set of its break).
pub(crate) fn cell_starts_by_vts(
    image: &Placed<'_>,
    video_ts: &Path,
) -> Result<Vec<(u8, u32)>, String> {
    let mut starts = Vec::new();
    for vts in 1..=99u8 {
        if !video_ts.join(format!("VTS_{vts:02}_0.IFO")).is_file() {
            break;
        }
        let vtsi = read_vtsi(video_ts, vts)?;
        let Ok(first) = image.vob_sector(vts) else {
            continue;
        };
        starts.extend(
            vtsi.address_cells()
                .iter()
                .map(|c| (vts, first.saturating_add(c.first_sector))),
        );
    }
    Ok(starts)
}

/// A time (90 kHz) as frames and milliseconds: `frame 45 (1501.50 ms)`.
#[must_use]
pub fn time_text(time_90k: u64, standard: VideoStandard) -> String {
    let frame = time_90k.saturating_add(frame_90k(standard) / 2) / frame_90k(standard);
    format!("frame {frame} ({:.2} ms)", millis(time_90k))
}

/// Milliseconds of a 90 kHz time.
#[must_use]
pub fn millis(time_90k: u64) -> f64 {
    // `as` is exact for times below 2^53 ticks (more than 3000 years).
    time_90k as f64 / 90.0
}

/// The layer break of the DVD-9 image `image` for writing it (M6.515): the one `project` keeps for the image it built
/// there (`Project::built_image_layer_break`), else its note beside it ([`image_layer_break`]).
#[must_use]
pub fn layer_break_for(
    project: &disccraft_project::Project,
    image: &std::path::Path,
) -> Option<u32> {
    project
        .built_image_layer_break(image)
        .map(|found| found.sector)
        .filter(|sector| *sector > 0)
        .or_else(|| image_layer_break(image))
}

/// The layer break of the DVD-9 image `image` as its note beside it says (`LayerBreak=` of `<name>.layerbreak.txt`):
/// the sectors it puts on layer 0, for writing it on a dual-layer disc (M9.42); `None` without a note.
#[must_use]
pub fn image_layer_break(image: &std::path::Path) -> Option<u32> {
    let note = std::fs::read_to_string(image.with_extension("layerbreak.txt")).ok()?;
    note.lines()
        .find_map(|line| line.strip_prefix("LayerBreak="))
        .and_then(|sectors| sectors.trim().parse::<u32>().ok())
        .filter(|sectors| *sectors > 0)
}

/// `<name>.layerbreak.txt`: the break sector first (as before), then the layers and where the break is.
fn note_text(found: &LayerBreak, standard: VideoStandard) -> String {
    let mut text = format!(
        "LayerBreak={}\nTotalSectors={}\nLayer0Sectors={}\nLayer1Sectors={}\nMode={}\n",
        found.sector,
        found.total_sectors,
        found.sector,
        found.layer1_sectors(),
        if found.manual { "Manual" } else { "Auto" },
    );
    if let Some(place) = &found.place {
        let frame_ticks = frame_90k(standard);
        text.push_str(&format!(
            "Title={}\nVTS={}\nCell={}\nFrame={}\nTimeMs={:.2}\n",
            place.title,
            place.vts,
            place.cell,
            place.time_90k.saturating_add(frame_ticks / 2) / frame_ticks,
            millis(place.time_90k),
        ));
    }
    if let Some(requested) = found.requested_90k {
        text.push_str(&format!(
            "RequestedFrame={}\nAsRequested={}\n",
            requested / frame_90k(standard),
            if found.as_requested() == Some(true) {
                "yes"
            } else {
                "no"
            },
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{LayerBreak, LayerBreakPlace, note_text, time_text};
    use disccraft_project::VideoStandard;

    #[test]
    fn the_note_and_the_check() {
        let mut found = LayerBreak {
            sector: 600,
            total_sectors: 1000,
            manual: true,
            place: Some(LayerBreakPlace {
                timeline: 5,
                title: 1,
                vts: 1,
                cell: 3,
                time_90k: 45 * 3003,
            }),
            requested_90k: Some(45 * 3003),
        };
        assert_eq!(found.layer1_sectors(), 400);
        assert_eq!(found.as_requested(), Some(true));
        let note = note_text(&found, VideoStandard::Ntsc);
        assert!(
            note.starts_with("LayerBreak=600\nTotalSectors=1000\n"),
            "{note}"
        );
        for line in [
            "Layer1Sectors=400",
            "Mode=Manual",
            "Cell=3",
            "Frame=45",
            "TimeMs=1501.50",
            "AsRequested=yes",
        ] {
            assert!(note.lines().any(|l| l == line), "{line} in {note}");
        }
        found.requested_90k = Some(46 * 3003);
        assert_eq!(found.as_requested(), Some(false));
        found.manual = false;
        found.requested_90k = None;
        assert_eq!(found.as_requested(), None);
        assert_eq!(
            time_text(25 * 3600, VideoStandard::Pal),
            "frame 25 (1000.00 ms)"
        );
    }

    /// M9.42: the burner takes an image's layer break from the note beside it.
    #[test]
    fn the_layer_break_is_read_back_from_the_note() {
        let dir = std::env::temp_dir().join(format!("disccraft-layer-note-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let image = dir.join("disc.iso");
        assert_eq!(super::image_layer_break(&image), None);
        let found = LayerBreak {
            sector: 2_030_528,
            total_sectors: 4_003_200,
            manual: false,
            place: None,
            requested_90k: None,
        };
        std::fs::write(
            image.with_extension("layerbreak.txt"),
            note_text(&found, VideoStandard::Ntsc),
        )
        .unwrap();
        assert_eq!(super::image_layer_break(&image), Some(2_030_528));
        std::fs::write(
            image.with_extension("layerbreak.txt"),
            "LayerBreak=nonsense
",
        )
        .unwrap();
        assert_eq!(super::image_layer_break(&image), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// M6.515: writing an image takes the layer break the project keeps for the image it built there, else the
    /// note beside the image, else none.
    #[test]
    fn the_projects_layer_break_comes_before_the_note() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("disccraft-layer-for-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let image = dir.join("disc.iso");
        std::fs::write(&image, vec![0_u8; 8192])?;
        let mut project = disccraft_project::Project::default();
        assert_eq!(super::layer_break_for(&project, &image), None);
        std::fs::write(image.with_extension("layerbreak.txt"), "LayerBreak=3\n")?;
        assert_eq!(super::layer_break_for(&project, &image), Some(3));
        let found = LayerBreak {
            sector: 2,
            total_sectors: 4,
            manual: false,
            place: None,
            requested_90k: None,
        };
        assert!(project.note_built_image(&image, 8192, Some(found)));
        assert_eq!(super::layer_break_for(&project, &image), Some(2));
        // The note alone, once the image is no longer the one built (another size).
        std::fs::write(&image, vec![0_u8; 4096])?;
        assert_eq!(super::layer_break_for(&project, &image), Some(3));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
