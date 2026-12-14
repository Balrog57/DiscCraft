//! DVD-Video ISO image writer (UDF 1.02 + ISO 9660 bridge).

use crate::desc::{self, Extent, Fid};
use crate::iso9660::{self, DirEntry, PvdParams};
use crate::rom::{RomTree, RootRefs};
use crate::tree::TreeContent;
use std::error::Error;
use std::fmt;
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

const SECTOR_SIZE: u64 = 2048;
const SECTOR_SIZE_U32: u32 = 2048;
const PARTITION_START_BASE: u32 = 261;
const MAIN_VDS_SECTOR: u32 = 32;
const RESERVE_VDS_SECTOR: u32 = 48;
const LVID_SECTOR: u32 = 64;
const LVID_TD_SECTOR: u32 = 65;
const ANCHOR_SECTOR: u32 = 256;
/// Unused sectors left before each BUP, so that it never shares an ECC block (16 sectors) with its IFO; the IFOs
/// count them in their sets (`disccraft_ifo::BUP_GAP_SECTORS`).
pub const BUP_GAP_SECTORS: u32 = 16;
/// Unique IDs (ECMA-167 4/14.9.11, UDF 3.2.1.1): 0 for the root, 16 for VIDEO_TS (1 to 15 are reserved), then one
/// for each file.
const FIRST_FILE_UNIQUE_ID: u64 = 17;
const VDS_EXTENT_BYTES: u32 = 16 * 2048;
const LVID_EXTENT_BYTES: u32 = 2 * 2048;

static ZERO_CHUNK: [u8; 65536] = [0u8; 65536];
/// How much of a file is copied into the image at a time, at the most (M6.1010: it was 64 KiB).
const COPIED_AT_ONCE: u64 = 1 << 20;

/// One file to place in `VIDEO_TS`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageFile {
    /// File name, for example `VIDEO_TS.IFO`.
    pub name: String,
    /// Source file path.
    pub source: PathBuf,
}

/// Summary of a written image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IsoReport {
    /// Total sectors in the image.
    pub sectors: u32,
    /// Absolute sector of the first file data extent.
    pub first_file_sector: u32,
}

/// Errors produced by image writing and reading.
#[derive(Debug)]
pub enum UdfError {
    /// I/O error.
    Io {
        /// Path involved.
        path: String,
        /// Error message.
        message: String,
    },
    /// Invalid image or input.
    Invalid(String),
}

impl fmt::Display for UdfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, message } => write!(f, "I/O error for {path}: {message}"),
            Self::Invalid(message) => write!(f, "invalid image: {message}"),
        }
    }
}

impl Error for UdfError {}

#[allow(dead_code)] // layout fields kept for diagnostics
struct FileMeta {
    name: String,
    iso_name: String,
    source: PathBuf,
    size: u64,
    fe_lbn: u32,
    data_lbn: u32,
    data_sectors: u32,
    iso_extent: u32,
    /// Unused sectors left before the file's data (a BUP's gap, or one that moves it and the files after it).
    gap_before: u32,
}

struct VideoItem {
    name: String,
    fe_lbn: u32,
    iso_extent: u32,
    size: u64,
}

#[allow(dead_code)] // layout fields kept for diagnostics
struct IsoSizes {
    root_size: u64,
    video_size: u64,
    video_sectors: u32,
    partition_start: u32,
    path_table_size: u32,
}

impl IsoSizes {
    /// The sectors the root directory takes after the content when it is too long for its own sector (0: it
    /// stays there).
    fn moved_root_sectors(&self) -> u32 {
        if self.root_size > SECTOR_SIZE {
            u32::try_from(self.root_size.div_ceil(SECTOR_SIZE)).unwrap_or(u32::MAX)
        } else {
            0
        }
    }

    /// The sectors one path table takes after the content when it is too long for its own sector (0: both stay).
    fn moved_path_sectors(&self) -> u32 {
        if u64::from(self.path_table_size) > SECTOR_SIZE {
            self.path_table_size.div_ceil(SECTOR_SIZE_U32)
        } else {
            0
        }
    }
}

struct UdfSizes {
    root_fids_sectors: u32,
    video_fids_sectors: u32,
}

#[allow(dead_code)] // layout fields kept for diagnostics
struct UdfLbns {
    fsd: u32,
    td: u32,
    root_fe: u32,
    root_fids: u32,
    video_fe: u32,
    video_fids: u32,
    file_data: u32,
}

#[allow(dead_code)] // layout fields kept for diagnostics
struct Plan {
    lbns: UdfLbns,
    partition_start: u32,
    partition_length: u32,
    file_data_lbn: u32,
    data_sectors: u32,
    total_sectors: u32,
    first_file_sector: u32,
    file_count: u32,
    /// Directories: the root, VIDEO_TS and the DVD-ROM content's.
    dir_count: u32,
    next_unique_id: u64,
    /// The ISO 9660 root directory's sector, and the two path tables'.
    iso_root: u32,
    path_tables: (u32, u32),
}

struct IsoBytes {
    pvd: [u8; 2048],
    term: [u8; 2048],
    path_l: Vec<u8>,
    path_m: Vec<u8>,
    root_dir: Vec<u8>,
    video_dir: Vec<u8>,
}

/// Order DVD-Video file names according to the usual `VIDEO_TS` sequence.
pub fn dvd_file_order(names: &[String]) -> Vec<String> {
    let mut out = names.to_vec();
    out.sort_by_key(|a| order_key(a));
    out
}

/// Write a DVD-Video ISO image.
pub fn write_dvd_iso(
    video_ts: &[ImageFile],
    label: &str,
    out: &Path,
    unix_time: i64,
) -> Result<IsoReport, UdfError> {
    write_dvd_iso_with_rom(video_ts, &TreeContent::default(), label, out, unix_time)
}

/// The names in the root of a DVD-Video image that DVD-ROM content may not use.
pub const DVD_ROOT_NAMES: [&str; 2] = ["VIDEO_TS", "AUDIO_TS"];

/// Write a DVD-Video ISO image with DVD-ROM content: `rom` files and folders (paths with `/` between folder names)
/// that a computer sees in the root beside `VIDEO_TS`. They are placed after the video files, which stay where they
/// are without the content.
///
/// # Errors
///
/// As [`write_dvd_iso`], and when the content cannot be written (a name the file systems cannot hold, a folder
/// named `VIDEO_TS`, a path more than seven folders deep, a file of 4 GB or more).
pub fn write_dvd_iso_with_rom(
    video_ts: &[ImageFile],
    rom: &TreeContent,
    label: &str,
    out: &Path,
    unix_time: i64,
) -> Result<IsoReport, UdfError> {
    write_dvd_iso_with_gaps(video_ts, &[], rom, label, out, unix_time)
}

/// [`write_dvd_iso_with_rom`] with `gaps` unused sectors left before the named video files (a title set moved to put a
/// dual-layer disc's layer break at the start of an ECC block; its start in `VIDEO_TS.IFO` must say so).
///
/// # Errors
///
/// As [`write_dvd_iso_with_rom`].
pub fn write_dvd_iso_with_gaps(
    video_ts: &[ImageFile],
    gaps: &[(String, u32)],
    rom: &TreeContent,
    label: &str,
    out: &Path,
    unix_time: i64,
) -> Result<IsoReport, UdfError> {
    let before = unused_before(video_ts, gaps);
    write_dvd_iso_spaced(video_ts, &before, rom, label, out, unix_time, &|_| {})
}

/// The unused sectors before each file of `video_ts` as DiscCraft lays a disc out: [`BUP_GAP_SECTORS`] before each BUP,
/// and `gaps` more before the named files.
#[must_use]
pub fn unused_before(video_ts: &[ImageFile], gaps: &[(String, u32)]) -> Vec<u32> {
    video_ts
        .iter()
        .map(|file| {
            let own = if is_backup(&file.name) {
                BUP_GAP_SECTORS
            } else {
                0
            };
            gaps.iter()
                .filter(|(name, _)| *name == file.name)
                .fold(own, |sum, (_, sectors)| sum.saturating_add(*sectors))
        })
        .collect()
}

/// Where a DVD-Video image has its video files ([`dvd_iso_layout`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DvdLayout {
    /// The image's sectors.
    pub sectors: u32,
    /// The first sector of each video file, in the order they were given in.
    pub starts: Vec<u32>,
}

/// Where [`write_dvd_iso_spaced`] puts `video_ts`, without writing the image (M6.1010: a dual-layer disc's layer break
/// is settled before its 8 GB are written).
///
/// # Errors
///
/// As [`write_dvd_iso_spaced`] for files an image cannot hold.
pub fn dvd_iso_layout(
    video_ts: &[ImageFile],
    before: &[u32],
    rom: &TreeContent,
) -> Result<DvdLayout, UdfError> {
    let PlannedIso { metas, plan, .. } = plan_iso(video_ts, before, rom, 0)?;
    let starts = metas
        .iter()
        .map(|meta| checked_add_u32(plan.partition_start, meta.data_lbn, "file sector"))
        .collect::<Result<Vec<u32>, UdfError>>()?;
    Ok(DvdLayout {
        sectors: plan.total_sectors,
        starts,
    })
}

/// An image planned: its files, their places, and the directories' sizes.
struct PlannedIso {
    metas: Vec<FileMeta>,
    rom: RomTree,
    sizes: IsoSizes,
    plan: Plan,
    date: [u8; 7],
}

/// Plans the image of `video_ts` with `before[n]` unused sectors before file `n` and the content `rom`.
fn plan_iso(
    video_ts: &[ImageFile],
    before: &[u32],
    rom: &TreeContent,
    unix_time: i64,
) -> Result<PlannedIso, UdfError> {
    let mut metas = prepare_files(video_ts)?;
    for (meta, sectors) in metas.iter_mut().zip(before) {
        meta.gap_before = *sectors;
    }
    let mut rom = RomTree::build(rom, &DVD_ROOT_NAMES)?;
    let date = iso9660::ecma_date(unix_time);
    let sizes = compute_iso_sizes(&metas, &rom, date)?;
    let fid_sizes = compute_fid_sizes(&metas, &rom)?;
    let plan = allocate_plan(&sizes, &mut metas, &fid_sizes, &mut rom)?;
    Ok(PlannedIso {
        metas,
        rom,
        sizes,
        plan,
        date,
    })
}

/// [`write_dvd_iso_with_rom`] with exactly `before[n]` unused sectors left before file `n` of `video_ts`, the BUPs'
/// gap of [`BUP_GAP_SECTORS`] included (M6.900: an image of another tool's `VIDEO_TS` folder, whose IFOs say where the
/// files are). `copied` is told of each of the files once it is in the image (M6.1052: it may go then, so that a disc that
/// was made for the image is not on the drive twice).
///
/// # Errors
///
/// As [`write_dvd_iso_with_rom`].
pub fn write_dvd_iso_spaced(
    video_ts: &[ImageFile],
    before: &[u32],
    rom: &TreeContent,
    label: &str,
    out: &Path,
    unix_time: i64,
    copied: &dyn Fn(&Path),
) -> Result<IsoReport, UdfError> {
    let out_path = out.to_string_lossy().into_owned();
    let PlannedIso {
        metas,
        rom,
        sizes: iso_sizes,
        plan,
        date,
    } = plan_iso(video_ts, before, rom, unix_time)?;
    let iso_bytes = build_iso_bytes(
        &iso_volume_label(label, out, unix_time),
        &plan,
        (&metas, &rom),
        &iso_sizes,
        date,
        unix_time,
    )?;

    let file = File::create(out).map_err(|e| io_error(&out_path, e))?;
    let mut writer = BufWriter::new(file);
    let mut cursor = 0u64;

    write_iso_sectors(
        &mut writer,
        &mut cursor,
        &iso_bytes,
        &plan,
        label,
        unix_time,
        &out_path,
    )?;
    write_udf_sectors(
        &mut writer,
        &mut cursor,
        &plan,
        label,
        unix_time,
        (&metas, &rom),
        &out_path,
    )?;
    write_file_data(&mut writer, &mut cursor, &plan, (&metas, copied), &out_path)?;
    let refs = RootRefs {
        partition_start: plan.partition_start,
        root_fe_lbn: plan.lbns.root_fe,
        root_iso: (plan.iso_root, iso_sizes.root_size),
        date,
        unix_time,
    };
    write_rom(
        &mut writer,
        &mut cursor,
        (&rom, refs),
        (&plan, &iso_bytes),
        &out_path,
    )?;
    write_final_anchor(&mut writer, &mut cursor, &plan, &out_path)?;

    writer.flush().map_err(|e| io_error(&out_path, e))?;

    Ok(IsoReport {
        sectors: plan.total_sectors,
        first_file_sector: plan.first_file_sector,
    })
}

fn prepare_files(video_ts: &[ImageFile]) -> Result<Vec<FileMeta>, UdfError> {
    let mut metas = Vec::with_capacity(video_ts.len());

    for item in video_ts {
        let size = file_size(&item.source)?;
        // An ISO 9660 directory record holds a 32-bit length: a longer file would be cut short there.
        if size > u64::from(u32::MAX) {
            return Err(invalid(format!(
                "{}: a file of 4 GiB or more cannot be in the image",
                item.name
            )));
        }
        let iso_name = iso9660::sanitize_file_name(&item.name);
        metas.push(FileMeta {
            name: item.name.clone(),
            iso_name,
            source: item.source.clone(),
            size,
            fe_lbn: 0,
            data_lbn: 0,
            data_sectors: 0,
            iso_extent: 0,
            gap_before: 0,
        });
    }

    Ok(metas)
}

fn file_size(path: &Path) -> Result<u64, UdfError> {
    let path_str = path.to_string_lossy().into_owned();
    let meta = std::fs::metadata(path).map_err(|e| io_error(&path_str, e))?;
    Ok(meta.len())
}

fn compute_iso_sizes(
    metas: &[FileMeta],
    rom: &RomTree,
    date: [u8; 7],
) -> Result<IsoSizes, UdfError> {
    let video_entries: Vec<DirEntry> = metas
        .iter()
        .map(|m| DirEntry {
            name: m.iso_name.clone(),
            extent: 0,
            size: m.size,
            is_dir: false,
            date: None,
        })
        .collect();

    let video_size = iso9660::directory_records(
        iso9660::VIDEO_DIR_SECTOR,
        0,
        iso9660::ROOT_DIR_SECTOR,
        0,
        &video_entries,
        date,
    )
    .len() as u64;

    let mut root_entries = vec![DirEntry {
        name: String::from("VIDEO_TS"),
        extent: iso9660::VIDEO_DIR_SECTOR,
        size: video_size,
        is_dir: true,
        date: None,
    }];
    root_entries.extend(rom.root_iso_entries(0));

    let root_size = iso9660::directory_records(
        iso9660::ROOT_DIR_SECTOR,
        0,
        iso9660::ROOT_DIR_SECTOR,
        0,
        &root_entries,
        date,
    )
    .len() as u64;

    let video_sectors = u32_from_u64(video_size / SECTOR_SIZE, "VIDEO_TS ISO sectors")?;
    let after_video = checked_add_u32(
        iso9660::VIDEO_DIR_SECTOR,
        video_sectors,
        "ISO directory end",
    )?;
    let partition_start = if after_video > PARTITION_START_BASE {
        after_video
    } else {
        PARTITION_START_BASE
    };

    let path_entries = rom.path_entries(
        iso9660::ROOT_DIR_SECTOR,
        &[("VIDEO_TS", iso9660::VIDEO_DIR_SECTOR)],
        0,
    );

    let path_table = iso9660::path_table(&path_entries, false);
    let path_table_size = u32_from_u64(path_table.len() as u64, "path table size")?;

    Ok(IsoSizes {
        root_size,
        video_size,
        video_sectors,
        partition_start,
        path_table_size,
    })
}

fn compute_fid_sizes(metas: &[FileMeta], rom: &RomTree) -> Result<UdfSizes, UdfError> {
    let mut root_fids = vec![
        Fid {
            name: None,
            is_dir: true,
            icb_lbn: 0,
        },
        Fid {
            name: Some(String::from("VIDEO_TS")),
            is_dir: true,
            icb_lbn: 0,
        },
    ];
    root_fids.extend(rom.root_fids());

    let mut video_names: Vec<String> = metas.iter().map(|m| m.iso_name.clone()).collect();
    video_names.sort();

    let mut video_fids = vec![Fid {
        name: None,
        is_dir: true,
        icb_lbn: 0,
    }];
    for name in video_names {
        video_fids.push(Fid {
            name: Some(name),
            is_dir: false,
            icb_lbn: 0,
        });
    }

    let root_len = desc::file_identifier_descriptors(0, &root_fids).len();
    let video_len = desc::file_identifier_descriptors(0, &video_fids).len();

    Ok(UdfSizes {
        root_fids_sectors: fid_sector_count(root_len)?,
        video_fids_sectors: fid_sector_count(video_len)?,
    })
}

fn allocate_plan(
    iso_sizes: &IsoSizes,
    metas: &mut [FileMeta],
    sizes: &UdfSizes,
    rom: &mut RomTree,
) -> Result<Plan, UdfError> {
    let partition_start = iso_sizes.partition_start;
    let mut lbn = 0u32;

    let fsd = lbn;
    lbn = inc_u32(lbn, "UDF LBN")?;
    let td = lbn;
    lbn = inc_u32(lbn, "UDF LBN")?;
    let root_fe = lbn;
    lbn = inc_u32(lbn, "UDF LBN")?;
    let root_fids = lbn;
    lbn = checked_add_u32(lbn, sizes.root_fids_sectors, "UDF LBN")?;
    let video_fe = lbn;
    lbn = inc_u32(lbn, "UDF LBN")?;
    let video_fids = lbn;
    lbn = checked_add_u32(lbn, sizes.video_fids_sectors, "UDF LBN")?;

    for meta in metas.iter_mut() {
        meta.fe_lbn = lbn;
        lbn = inc_u32(lbn, "UDF LBN")?;
    }

    let file_data = lbn;
    let mut data_lbn = file_data;
    let mut data_sectors = 0u32;

    for meta in metas.iter_mut() {
        let sectors = sectors_for_size(meta.size)?;
        let sectors = u32_from_u64(sectors, "file data sectors")?;
        data_lbn = checked_add_u32(data_lbn, meta.gap_before, "file data LBN")?;
        data_sectors = checked_add_u32(data_sectors, meta.gap_before, "file data sectors")?;
        meta.data_lbn = data_lbn;
        meta.data_sectors = sectors;
        meta.iso_extent = checked_add_u32(partition_start, data_lbn, "ISO file extent")?;
        data_lbn = checked_add_u32(data_lbn, sectors, "file data LBN")?;
        data_sectors = checked_add_u32(data_sectors, sectors, "file data sectors")?;
    }

    let video_end = checked_add_u32(file_data, data_sectors, "partition length")?;
    let video_unique = FIRST_FILE_UNIQUE_ID
        .checked_add(metas.len() as u64)
        .ok_or_else(|| invalid("unique id overflow"))?;
    // The DVD-ROM content after the video, with the ISO 9660 root directory and path tables among it when they
    // are too long for their own sectors.
    let (moved_root, moved_path) = (
        iso_sizes.moved_root_sectors(),
        iso_sizes.moved_path_sectors(),
    );
    let extra = moved_path
        .checked_mul(2)
        .and_then(|path| path.checked_add(moved_root))
        .ok_or_else(|| invalid("ISO 9660 directory overflow"))?;
    let (extra_lbn, partition_length, next_unique_id) =
        rom.layout(video_end, extra, video_unique)?;
    let extra_sector = checked_add_u32(partition_start, extra_lbn, "ISO 9660 sector")?;
    let iso_root = if moved_root > 0 {
        extra_sector
    } else {
        iso9660::ROOT_DIR_SECTOR
    };
    let path_tables = if moved_path > 0 {
        let l = checked_add_u32(extra_sector, moved_root, "path table sector")?;
        (l, checked_add_u32(l, moved_path, "path table sector")?)
    } else {
        (iso9660::PATH_TABLE_L_SECTOR, iso9660::PATH_TABLE_M_SECTOR)
    };
    let total = checked_add_u64(
        partition_start as u64,
        partition_length as u64,
        "total sectors",
    )?;
    let total = total
        .checked_add(1)
        .ok_or_else(|| invalid("total sectors overflow"))?;
    let total = u32_from_u64(total, "total sectors")?;

    let first_file_sector = checked_add_u32(partition_start, file_data, "first file sector")?;
    let file_count = u32_from_u64(
        (metas.len() as u64).saturating_add(rom.files.len() as u64),
        "file count",
    )?;
    let dir_count = u32_from_u64((rom.dirs.len() as u64).saturating_add(2), "directory count")?;

    Ok(Plan {
        lbns: UdfLbns {
            fsd,
            td,
            root_fe,
            root_fids,
            video_fe,
            video_fids,
            file_data,
        },
        partition_start,
        partition_length,
        file_data_lbn: file_data,
        data_sectors,
        total_sectors: total,
        first_file_sector,
        file_count,
        dir_count,
        next_unique_id,
        iso_root,
        path_tables,
    })
}

fn build_iso_bytes(
    label: &str,
    plan: &Plan,
    (metas, rom): (&[FileMeta], &RomTree),
    sizes: &IsoSizes,
    date: [u8; 7],
    unix_time: i64,
) -> Result<IsoBytes, UdfError> {
    let video_items = build_video_items(metas);
    let video_entries = final_video_entries(&video_items);

    let mut root_entries = vec![DirEntry {
        name: String::from("VIDEO_TS"),
        extent: iso9660::VIDEO_DIR_SECTOR,
        size: sizes.video_size,
        is_dir: true,
        date: None,
    }];
    root_entries.extend(rom.root_iso_entries(plan.partition_start));

    let root_dir = iso9660::directory_records(
        plan.iso_root,
        sizes.root_size,
        plan.iso_root,
        sizes.root_size,
        &root_entries,
        date,
    );

    let video_dir = iso9660::directory_records(
        iso9660::VIDEO_DIR_SECTOR,
        sizes.video_size,
        plan.iso_root,
        sizes.root_size,
        &video_entries,
        date,
    );

    let path_entries = rom.path_entries(
        plan.iso_root,
        &[("VIDEO_TS", iso9660::VIDEO_DIR_SECTOR)],
        plan.partition_start,
    );

    let path_l = iso9660::path_table(&path_entries, false);
    let path_m = iso9660::path_table(&path_entries, true);
    let volume_id = iso9660::sanitize_volume_id(label);

    let params = PvdParams {
        volume_id: &volume_id,
        volume_space_size: plan.total_sectors,
        path_table_size: sizes.path_table_size,
        path_tables: plan.path_tables,
        root_extent: plan.iso_root,
        root_size: sizes.root_size,
        creation_time: unix_time,
        modification_time: unix_time,
    };

    Ok(IsoBytes {
        pvd: iso9660::pvd(&params),
        term: iso9660::terminator(),
        path_l,
        path_m,
        root_dir,
        video_dir,
    })
}

fn write_iso_sectors<W: Write>(
    w: &mut W,
    cursor: &mut u64,
    bytes: &IsoBytes,
    plan: &Plan,
    label: &str,
    unix_time: i64,
    path: &str,
) -> Result<(), UdfError> {
    write_iso_head(w, cursor, bytes, path)?;
    write_vds_regions(w, cursor, plan, label, unix_time, path)?;
    write_iso_bridge(w, cursor, bytes, plan, path)?;
    Ok(())
}

fn write_iso_head<W: Write>(
    w: &mut W,
    cursor: &mut u64,
    bytes: &IsoBytes,
    path: &str,
) -> Result<(), UdfError> {
    write_zeros_to(w, cursor, sector_bytes(iso9660::PVD_SECTOR)?, path)?;
    write_sector(w, cursor, iso9660::PVD_SECTOR, &bytes.pvd, path)?;
    write_sector(w, cursor, iso9660::TERMINATOR_SECTOR, &bytes.term, path)?;

    write_sector(w, cursor, 18, &desc::vrs_sector(b"BEA01"), path)?;
    write_sector(w, cursor, 19, &desc::vrs_sector(b"NSR02"), path)?;
    write_sector(w, cursor, 20, &desc::vrs_sector(b"TEA01"), path)?;
    Ok(())
}

fn write_vds_regions<W: Write>(
    w: &mut W,
    cursor: &mut u64,
    plan: &Plan,
    label: &str,
    unix_time: i64,
    path: &str,
) -> Result<(), UdfError> {
    write_zeros_to(w, cursor, sector_bytes(MAIN_VDS_SECTOR)?, path)?;
    write_vds_set(w, cursor, MAIN_VDS_SECTOR, plan, label, unix_time, path)?;

    write_zeros_to(w, cursor, sector_bytes(RESERVE_VDS_SECTOR)?, path)?;
    write_vds_set(w, cursor, RESERVE_VDS_SECTOR, plan, label, unix_time, path)?;

    write_zeros_to(w, cursor, sector_bytes(LVID_SECTOR)?, path)?;
    let lvid = desc::logical_volume_integrity(
        LVID_SECTOR,
        unix_time,
        plan.next_unique_id,
        plan.file_count,
        plan.dir_count,
        plan.partition_length as u64,
    );
    write_sector(w, cursor, LVID_SECTOR, &lvid, path)?;

    let td = desc::terminating_descriptor(LVID_TD_SECTOR);
    write_sector(w, cursor, LVID_TD_SECTOR, &td, path)?;

    write_zeros_to(w, cursor, sector_bytes(ANCHOR_SECTOR)?, path)?;
    let anchor = desc::anchor(
        ANCHOR_SECTOR,
        (VDS_EXTENT_BYTES, MAIN_VDS_SECTOR),
        (VDS_EXTENT_BYTES, RESERVE_VDS_SECTOR),
    );
    write_sector(w, cursor, ANCHOR_SECTOR, &anchor, path)?;
    Ok(())
}

fn write_vds_set<W: Write>(
    w: &mut W,
    cursor: &mut u64,
    start: u32,
    plan: &Plan,
    label: &str,
    unix_time: i64,
    path: &str,
) -> Result<(), UdfError> {
    let pvd =
        desc::primary_volume_descriptor(start, label, &volume_set_id(label, unix_time), unix_time);
    write_sector(w, cursor, start, &pvd, path)?;

    let iuvd =
        desc::implementation_use_volume_descriptor(checked_add_u32(start, 1, "VDS sector")?, label);
    write_sector(
        w,
        cursor,
        checked_add_u32(start, 1, "VDS sector")?,
        &iuvd,
        path,
    )?;

    let pd_loc = checked_add_u32(start, 2, "VDS sector")?;
    let pd = desc::partition_descriptor(pd_loc, plan.partition_start, plan.partition_length);
    write_sector(w, cursor, pd_loc, &pd, path)?;

    let lvd_loc = checked_add_u32(start, 3, "VDS sector")?;
    let lvd = desc::logical_volume_descriptor(lvd_loc, label, 0, (LVID_EXTENT_BYTES, LVID_SECTOR));
    write_sector(w, cursor, lvd_loc, &lvd, path)?;

    let usd_loc = checked_add_u32(start, 4, "VDS sector")?;
    let usd = desc::unallocated_space_descriptor(usd_loc);
    write_sector(w, cursor, usd_loc, &usd, path)?;

    let td_loc = checked_add_u32(start, 5, "VDS sector")?;
    let td = desc::terminating_descriptor(td_loc);
    write_sector(w, cursor, td_loc, &td, path)?;
    Ok(())
}

fn write_iso_bridge<W: Write>(
    w: &mut W,
    cursor: &mut u64,
    bytes: &IsoBytes,
    plan: &Plan,
    path: &str,
) -> Result<(), UdfError> {
    // Tables and a root directory too long for their sectors are written after the DVD-ROM content (`write_rom`).
    if plan.path_tables.0 == iso9660::PATH_TABLE_L_SECTOR {
        write_bytes_at(w, cursor, iso9660::PATH_TABLE_L_SECTOR, &bytes.path_l, path)?;
        write_bytes_at(w, cursor, iso9660::PATH_TABLE_M_SECTOR, &bytes.path_m, path)?;
    }
    if plan.iso_root == iso9660::ROOT_DIR_SECTOR {
        write_bytes_at(w, cursor, iso9660::ROOT_DIR_SECTOR, &bytes.root_dir, path)?;
    }
    write_bytes_at(w, cursor, iso9660::VIDEO_DIR_SECTOR, &bytes.video_dir, path)?;
    Ok(())
}

/// Writes the DVD-ROM content after the video files: the folders' entries and directories, a moved ISO 9660 root
/// directory and path tables, the files' entries, then the files' data.
fn write_rom<W: Write>(
    w: &mut W,
    cursor: &mut u64,
    (rom, refs): (&RomTree, RootRefs),
    (plan, bytes): (&Plan, &IsoBytes),
    path: &str,
) -> Result<(), UdfError> {
    let mut pieces: Vec<(u32, &[u8])> = Vec::new();
    let metadata = rom.metadata(refs)?;
    for (lbn, data) in &metadata {
        let sector = checked_add_u32(plan.partition_start, *lbn, "DVD-ROM content sector")?;
        pieces.push((sector, data.as_slice()));
    }
    if plan.iso_root != iso9660::ROOT_DIR_SECTOR {
        pieces.push((plan.iso_root, bytes.root_dir.as_slice()));
    }
    if plan.path_tables.0 != iso9660::PATH_TABLE_L_SECTOR {
        pieces.push((plan.path_tables.0, bytes.path_l.as_slice()));
        pieces.push((plan.path_tables.1, bytes.path_m.as_slice()));
    }
    pieces.sort_by_key(|(sector, _)| *sector);
    for (sector, data) in pieces {
        write_bytes_at(w, cursor, sector, data, path)?;
    }
    for file in &rom.files {
        let target = checked_add_u32(plan.partition_start, file.data_lbn, "file sector")?;
        write_zeros_to(w, cursor, sector_bytes(target)?, path)?;
        copy_file(w, &file.source, file.size, path)?;
        let allocated = checked_mul_u64(u64::from(file.sectors), SECTOR_SIZE, "file allocation")?;
        let pad = allocated
            .checked_sub(file.size)
            .ok_or_else(|| invalid("file padding underflow"))?;
        write_zero_bytes(w, pad, path)?;
        *cursor = cursor.saturating_add(allocated);
    }
    Ok(())
}

fn write_udf_sectors<W: Write>(
    w: &mut W,
    cursor: &mut u64,
    plan: &Plan,
    label: &str,
    unix_time: i64,
    (metas, rom): (&[FileMeta], &RomTree),
    path: &str,
) -> Result<(), UdfError> {
    write_zeros_to(w, cursor, sector_bytes(plan.partition_start)?, path)?;

    let root_fids = build_root_fids_bytes(plan, rom)?;
    let video_fids = build_video_fids_bytes(plan, metas)?;

    // Descriptors inside the partition carry their logical block number in it as their tag location (ECMA-167
    // 4/7.2.1), not the image sector they are written at.
    let fsd_loc = checked_add_u32(plan.partition_start, plan.lbns.fsd, "FSD sector")?;
    let fsd = desc::file_set_descriptor(plan.lbns.fsd, unix_time, label, plan.lbns.root_fe);
    write_sector(w, cursor, fsd_loc, &fsd, path)?;

    let td_loc = checked_add_u32(plan.partition_start, plan.lbns.td, "TD sector")?;
    let td = desc::terminating_descriptor(plan.lbns.td);
    write_sector(w, cursor, td_loc, &td, path)?;

    let root_fe_loc = checked_add_u32(plan.partition_start, plan.lbns.root_fe, "root FE sector")?;
    let root_fe = directory_entry_bytes(
        plan.lbns.root_fe,
        plan.lbns.root_fids,
        root_fids.len(),
        // Its own parent identifier, VIDEO_TS's and each of the content's root folders'.
        (
            0,
            u16::try_from(rom.root_dir_count().saturating_add(2)).unwrap_or(u16::MAX),
        ),
        unix_time,
    )?;
    write_sector(w, cursor, root_fe_loc, &root_fe, path)?;
    write_bytes_at(
        w,
        cursor,
        checked_add_u32(plan.partition_start, plan.lbns.root_fids, "root FID sector")?,
        &root_fids,
        path,
    )?;

    let video_fe_loc =
        checked_add_u32(plan.partition_start, plan.lbns.video_fe, "video FE sector")?;
    let video_fe = directory_entry_bytes(
        plan.lbns.video_fe,
        plan.lbns.video_fids,
        video_fids.len(),
        (16, 1),
        unix_time,
    )?;
    write_sector(w, cursor, video_fe_loc, &video_fe, path)?;
    write_bytes_at(
        w,
        cursor,
        checked_add_u32(
            plan.partition_start,
            plan.lbns.video_fids,
            "video FID sector",
        )?,
        &video_fids,
        path,
    )?;

    let mut unique = FIRST_FILE_UNIQUE_ID;
    for meta in metas {
        let fe_loc = checked_add_u32(plan.partition_start, meta.fe_lbn, "file FE sector")?;
        let fe = file_entry_bytes(meta, unique, unix_time)?;
        write_sector(w, cursor, fe_loc, &fe, path)?;
        unique = unique
            .checked_add(1)
            .ok_or_else(|| invalid("unique id overflow"))?;
    }

    Ok(())
}

fn write_file_data<W: Write>(
    w: &mut W,
    cursor: &mut u64,
    plan: &Plan,
    (metas, copied): (&[FileMeta], &dyn Fn(&Path)),
    path: &str,
) -> Result<(), UdfError> {
    for meta in metas {
        // Each file at its own sector (a BUP after the gap before it).
        let target = checked_add_u32(plan.partition_start, meta.data_lbn, "file sector")?;
        write_zeros_to(w, cursor, sector_bytes(target)?, path)?;
        copy_file(w, &meta.source, meta.size, path)?;

        let alloc_bytes =
            checked_mul_u64(meta.data_sectors as u64, SECTOR_SIZE, "file allocation")?;
        let pad = alloc_bytes
            .checked_sub(meta.size)
            .ok_or_else(|| invalid("file padding underflow"))?;
        write_zero_bytes(w, pad, path)?;
        *cursor = cursor.saturating_add(alloc_bytes);
        copied(&meta.source);
    }

    Ok(())
}

fn write_final_anchor<W: Write>(
    w: &mut W,
    cursor: &mut u64,
    plan: &Plan,
    path: &str,
) -> Result<(), UdfError> {
    let last = plan
        .total_sectors
        .checked_sub(1)
        .ok_or_else(|| invalid("empty image"))?;
    let anchor = desc::anchor(
        last,
        (VDS_EXTENT_BYTES, MAIN_VDS_SECTOR),
        (VDS_EXTENT_BYTES, RESERVE_VDS_SECTOR),
    );
    write_sector(w, cursor, last, &anchor, path)?;
    Ok(())
}

fn build_root_fids_bytes(plan: &Plan, rom: &RomTree) -> Result<Vec<u8>, UdfError> {
    let first = plan.lbns.root_fids;
    let mut fids = vec![
        Fid {
            name: None,
            is_dir: true,
            icb_lbn: plan.lbns.root_fe,
        },
        Fid {
            name: Some(String::from("VIDEO_TS")),
            is_dir: true,
            icb_lbn: plan.lbns.video_fe,
        },
    ];
    fids.extend(rom.root_fids());
    Ok(desc::file_identifier_descriptors(first, &fids))
}

fn build_video_fids_bytes(plan: &Plan, metas: &[FileMeta]) -> Result<Vec<u8>, UdfError> {
    let first = plan.lbns.video_fids;
    let items = build_video_items(metas);

    let mut fids = vec![Fid {
        name: None,
        is_dir: true,
        icb_lbn: plan.lbns.root_fe,
    }];

    for item in items {
        fids.push(Fid {
            name: Some(item.name),
            is_dir: false,
            icb_lbn: item.fe_lbn,
        });
    }

    Ok(desc::file_identifier_descriptors(first, &fids))
}

fn build_video_items(metas: &[FileMeta]) -> Vec<VideoItem> {
    let mut items: Vec<VideoItem> = metas
        .iter()
        .map(|m| VideoItem {
            name: m.iso_name.clone(),
            fe_lbn: m.fe_lbn,
            iso_extent: m.iso_extent,
            size: m.size,
        })
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    items
}

fn final_video_entries(items: &[VideoItem]) -> Vec<DirEntry> {
    items
        .iter()
        .map(|item| DirEntry {
            name: item.name.clone(),
            extent: item.iso_extent,
            size: item.size,
            is_dir: false,
            date: None,
        })
        .collect()
}

/// A directory's file entry. `(unique_id, links)`: its unique ID and the number of FIDs that identify it
/// (ECMA-167 4/14.9.6: its entry in its parent and the parent FIDs of its subdirectories). Its information length
/// is the size of its FIDs (4/14.9.10).
fn directory_entry_bytes(
    lbn: u32,
    fids_lbn: u32,
    fids_len: usize,
    (unique_id, links): (u64, u16),
    unix_time: i64,
) -> Result<Vec<u8>, UdfError> {
    let extents = if fids_len == 0 {
        Vec::new()
    } else {
        let len = u32::try_from(fids_len).map_err(|_| invalid("FID extent too large"))?;
        vec![Extent { lbn: fids_lbn, len }]
    };

    Ok(desc::file_entry(
        lbn,
        true,
        fids_len as u64,
        &extents,
        unique_id,
        unix_time,
        links,
    ))
}

/// A video file's entry. Its data is one allocation descriptor for every 2^30 - 2048 bytes: a short_ad's length has
/// 30 bits and its top two bits are the extent's type (ECMA-167 4/14.14.1.1), so a longer extent read as an
/// unrecorded one (M6.587; DiscCraft's own VOBs stop at 524,287 sectors, exactly one extent).
fn file_entry_bytes(meta: &FileMeta, unique_id: u64, unix_time: i64) -> Result<Vec<u8>, UdfError> {
    let lbn = meta.fe_lbn;
    let extents = if meta.size == 0 {
        vec![Extent {
            lbn: meta.data_lbn,
            len: SECTOR_SIZE_U32,
        }]
    } else {
        crate::rom::file_extents(meta.data_lbn, meta.size)?
    };

    Ok(desc::file_entry(
        lbn, false, meta.size, &extents, unique_id, unix_time, 1,
    ))
}

fn copy_file<W: Write>(
    w: &mut W,
    source: &Path,
    size: u64,
    out_path: &str,
) -> Result<(), UdfError> {
    let source_path = source.to_string_lossy().into_owned();
    let mut file = File::open(source).map_err(|e| io_error(&source_path, e))?;
    let mut remaining = size;
    let mut buf = vec![0u8; size.min(COPIED_AT_ONCE) as usize];

    while remaining > 0 {
        if crate::cancelled() {
            return Err(invalid(crate::CANCELLED));
        }
        let want = remaining.min(buf.len() as u64) as usize;
        let n = file
            .read(&mut buf[..want])
            .map_err(|e| io_error(&source_path, e))?;
        if n == 0 {
            return Err(invalid(format!("unexpected EOF for {source_path}")));
        }
        w.write_all(&buf[..n]).map_err(|e| io_error(out_path, e))?;
        remaining = remaining.saturating_sub(n as u64);
    }

    Ok(())
}

fn write_zeros_to<W: Write>(
    w: &mut W,
    cursor: &mut u64,
    target: u64,
    path: &str,
) -> Result<(), UdfError> {
    if *cursor > target {
        return Err(invalid("write cursor moved backwards"));
    }
    let delta = target
        .checked_sub(*cursor)
        .ok_or_else(|| invalid("zero gap overflow"))?;
    write_zero_bytes(w, delta, path)?;
    *cursor = target;
    Ok(())
}

fn write_sector<W: Write>(
    w: &mut W,
    cursor: &mut u64,
    sector: u32,
    data: &[u8],
    path: &str,
) -> Result<(), UdfError> {
    let target = sector_bytes(sector)?;
    write_zeros_to(w, cursor, target, path)?;

    if data.len() > SECTOR_SIZE as usize {
        return Err(invalid("sector data too large"));
    }

    w.write_all(data).map_err(|e| io_error(path, e))?;
    let pad = (SECTOR_SIZE as usize).saturating_sub(data.len());
    write_zero_bytes(w, pad as u64, path)?;
    *cursor = target.saturating_add(SECTOR_SIZE);
    Ok(())
}

fn write_bytes_at<W: Write>(
    w: &mut W,
    cursor: &mut u64,
    sector: u32,
    data: &[u8],
    path: &str,
) -> Result<(), UdfError> {
    let target = sector_bytes(sector)?;
    write_zeros_to(w, cursor, target, path)?;
    w.write_all(data).map_err(|e| io_error(path, e))?;

    let rem = data.len() % (SECTOR_SIZE as usize);
    let pad = if rem == 0 {
        0
    } else {
        SECTOR_SIZE as usize - rem
    };
    write_zero_bytes(w, pad as u64, path)?;
    *cursor = target
        .saturating_add(data.len() as u64)
        .saturating_add(pad as u64);
    Ok(())
}

fn write_zero_bytes<W: Write>(w: &mut W, bytes: u64, path: &str) -> Result<(), UdfError> {
    let mut remaining = bytes;
    while remaining > 0 {
        let n = remaining.min(ZERO_CHUNK.len() as u64) as usize;
        w.write_all(&ZERO_CHUNK[..n])
            .map_err(|e| io_error(path, e))?;
        remaining = remaining.saturating_sub(n as u64);
    }
    Ok(())
}

fn sector_bytes(sector: u32) -> Result<u64, UdfError> {
    checked_mul_u64(sector as u64, SECTOR_SIZE, "sector offset")
}

fn sectors_for_size(size: u64) -> Result<u64, UdfError> {
    if size == 0 {
        Ok(1)
    } else {
        Ok(size.div_ceil(SECTOR_SIZE))
    }
}

fn fid_sector_count(len: usize) -> Result<u32, UdfError> {
    let sectors = (len as u64).div_ceil(SECTOR_SIZE);
    u32_from_u64(sectors, "FID sectors")
}

/// The ISO 9660 volume identifier: d-characters made from the label (which the UDF side keeps as it is), or from
/// the image's file name when the label has no letter or digit ISO 9660 can hold (a Japanese disc name), or
/// (M6.690) `DISC_` and the image's date when neither has (`運動会.iso`: it was a row of `_`).
fn iso_volume_label(label: &str, out: &Path, unix_time: i64) -> String {
    let readable = |text: &str| {
        let ids = iso9660::sanitize_a_d_chars(text, 32);
        ids.chars()
            .any(|ch| ch.is_ascii_alphanumeric())
            .then_some(ids)
    };
    let stem = out
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    readable(label)
        .or_else(|| readable(&stem))
        .unwrap_or_else(|| {
            let [year, month, day, ..] = iso9660::ecma_date(unix_time);
            format!(
                "DISC_{:04}{month:02}{day:02}",
                1900_u32.saturating_add(u32::from(year))
            )
        })
}

/// The volume set identifier (UDF 2.2.2.5): unique in its first 16 characters, the first 8 of them the hex digits
/// of the time, as Encore writes it, then the volume's name.
fn volume_set_id(label: &str, unix_time: i64) -> String {
    let stamp = u32::try_from(unix_time.rem_euclid(1 << 32)).unwrap_or(0);
    format!("{stamp:08x}{:8}{label}", "")
}

/// Whether `name` is the backup of an IFO (`VIDEO_TS.BUP`, `VTS_nn_0.BUP`), placed after a gap.
fn is_backup(name: &str) -> bool {
    name.to_ascii_uppercase().ends_with(".BUP")
}

fn order_key(name: &str) -> (u8, u32, u8, u8, String) {
    let up = name.to_ascii_uppercase();
    match up.as_str() {
        "VIDEO_TS.IFO" => return (0, 0, 0, 0, up),
        "VIDEO_TS.VOB" => return (1, 0, 0, 0, up),
        "VIDEO_TS.BUP" => return (2, 0, 0, 0, up),
        _ => {}
    }

    if let Some((nn, kind, idx)) = parse_vts(&up) {
        let sub = match kind {
            0 => 0,
            1 => idx.saturating_add(1),
            2 => 11,
            _ => 20,
        };
        return (3, nn, sub, 0, up);
    }

    (4, 0, 0, 0, up)
}

fn parse_vts(name: &str) -> Option<(u32, u8, u8)> {
    let rest = name.strip_prefix("VTS_")?;
    let mut it = rest.chars().peekable();

    let mut nn: u32 = 0;
    let mut count = 0usize;
    while let Some(&c) = it.peek() {
        let Some(d) = c.to_digit(10) else {
            break;
        };
        nn = nn.checked_mul(10)?.checked_add(d)?;
        count = count.checked_add(1)?;
        it.next()?;
    }

    if count == 0 {
        return None;
    }
    if it.next()? != '_' {
        return None;
    }

    let idx_digit = it.next()?.to_digit(10)?;
    let idx = u8::try_from(idx_digit).ok()?;
    if it.next()? != '.' {
        return None;
    }

    let ext: String = it.collect();
    let kind = match ext.as_str() {
        "IFO" => 0,
        "VOB" => 1,
        "BUP" => 2,
        _ => return None,
    };

    Some((nn, kind, idx))
}

fn inc_u32(value: u32, what: &str) -> Result<u32, UdfError> {
    checked_add_u32(value, 1, what)
}

fn checked_add_u32(a: u32, b: u32, what: &str) -> Result<u32, UdfError> {
    a.checked_add(b)
        .ok_or_else(|| invalid(format!("{what} overflow")))
}

fn checked_add_u64(a: u64, b: u64, what: &str) -> Result<u64, UdfError> {
    a.checked_add(b)
        .ok_or_else(|| invalid(format!("{what} overflow")))
}

fn checked_mul_u64(a: u64, b: u64, what: &str) -> Result<u64, UdfError> {
    a.checked_mul(b)
        .ok_or_else(|| invalid(format!("{what} overflow")))
}

fn u32_from_u64(value: u64, what: &str) -> Result<u32, UdfError> {
    u32::try_from(value).map_err(|_| invalid(format!("{what} too large")))
}

fn invalid(message: impl Into<String>) -> UdfError {
    UdfError::Invalid(message.into())
}

fn io_error(path: &str, err: std::io::Error) -> UdfError {
    UdfError::Io {
        path: path.to_string(),
        message: err.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{ImageFile, IsoReport, UdfError, dvd_file_order, invalid, io_error, write_dvd_iso};
    use crate::desc;
    use crate::read::{ListedFile, list_iso9660, list_udf};
    use std::fs;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn the_iso9660_label_falls_back_to_the_file_name() {
        use super::iso_volume_label;
        // 2026-12-06 12:00 UTC.
        let time = 1_796_558_400;
        assert_eq!(
            iso_volume_label("Summer Trip", Path::new("x.iso"), time),
            "SUMMER_TRIP"
        );
        assert_eq!(
            iso_volume_label("夏の旅行", Path::new("out/trip-2026.iso"), time),
            "TRIP_2026"
        );
        // M6.690: what ISO 9660 can hold of the name, not a `_` for each Japanese character; full-width digits as
        // digits; and the date when nothing is left of the name or the file's.
        assert_eq!(
            iso_volume_label("夏の旅行 2026", Path::new("a.iso"), time),
            "2026"
        );
        assert_eq!(
            iso_volume_label("運動会２０２６　秋", Path::new("a.iso"), time),
            "2026"
        );
        assert_eq!(
            iso_volume_label("夏", Path::new("夏.iso"), time),
            "DISC_20261206"
        );
    }

    #[test]
    fn a_video_file_over_one_extent_gets_two_allocation_descriptors() {
        // A short_ad's length has 30 bits (ECMA-167 4/14.14.1.1): 0x40000800 bytes in one would read as an
        // extent of another type. Until M6.587 the video files were always one extent.
        let meta = super::FileMeta {
            name: String::from("VTS_01_1.VOB"),
            iso_name: String::from("VTS_01_1.VOB"),
            source: PathBuf::new(),
            size: 0x3FFF_F800 + 4096,
            fe_lbn: 40,
            data_lbn: 100,
            data_sectors: 0x8_0001,
            iso_extent: 0,
            gap_before: 0,
        };
        let fe = super::file_entry_bytes(&meta, 16, 0).unwrap();
        let u32_at = |at: usize| u32::from_le_bytes(fe[at..at + 4].try_into().unwrap());
        let lea = usize::try_from(u32_at(168)).unwrap();
        assert_eq!(u32_at(172), 16, "two short_ads");
        let ads = 176 + lea;
        assert_eq!((u32_at(ads), u32_at(ads + 4)), (0x3FFF_F800, 100));
        assert_eq!((u32_at(ads + 8), u32_at(ads + 12)), (4096, 100 + 0x7_FFFF));
        assert_eq!(
            u64::from_le_bytes(fe[56..64].try_into().unwrap()),
            0x3FFF_F800 + 4096
        );
    }

    #[test]
    fn dvd_file_order_sorts() {
        let names = vec![
            String::from("VTS_02_0.IFO"),
            String::from("VIDEO_TS.BUP"),
            String::from("VTS_01_1.VOB"),
            String::from("VIDEO_TS.IFO"),
            String::from("VTS_01_0.IFO"),
            String::from("OTHER.TXT"),
        ];

        let got = dvd_file_order(&names);
        let want = vec![
            String::from("VIDEO_TS.IFO"),
            String::from("VIDEO_TS.BUP"),
            String::from("VTS_01_0.IFO"),
            String::from("VTS_01_1.VOB"),
            String::from("VTS_02_0.IFO"),
            String::from("OTHER.TXT"),
        ];

        assert_eq!(got, want);
    }

    #[test]
    fn roundtrip_lists_and_data() -> Result<(), UdfError> {
        let dir = temp_dir("roundtrip")?;
        let result = roundtrip_inner(&dir);
        fs::remove_dir_all(&dir).ok();
        result
    }

    fn roundtrip_inner(dir: &Path) -> Result<(), UdfError> {
        let ifo = dir.join("VIDEO_TS.IFO");
        let bup = dir.join("VIDEO_TS.BUP");
        let vts_ifo = dir.join("VTS_01_0.IFO");
        let vts_vob = dir.join("VTS_01_1.VOB");

        let ifo_bytes = vec![0xAAu8; 4096];
        let bup_bytes = vec![0xBBu8; 4096];
        let vts_ifo_bytes = vec![0xCCu8; 2048];
        let vts_vob_bytes = vec![0xDDu8; 6244];

        write_test_file(&ifo, &ifo_bytes)?;
        write_test_file(&bup, &bup_bytes)?;
        write_test_file(&vts_ifo, &vts_ifo_bytes)?;
        write_test_file(&vts_vob, &vts_vob_bytes)?;

        let video_ts = vec![
            ImageFile {
                name: String::from("VIDEO_TS.IFO"),
                source: ifo.clone(),
            },
            ImageFile {
                name: String::from("VIDEO_TS.BUP"),
                source: bup.clone(),
            },
            ImageFile {
                name: String::from("VTS_01_0.IFO"),
                source: vts_ifo.clone(),
            },
            ImageFile {
                name: String::from("VTS_01_1.VOB"),
                source: vts_vob.clone(),
            },
        ];

        let out = dir.join("image.iso");
        let report: IsoReport = write_dvd_iso(&video_ts, "TEST", &out, 0)?;

        let udf = list_udf(&out)?;
        let iso = list_iso9660(&out)?;
        assert_eq!(udf, iso);

        let ifo_sector = find_sector(&udf, "VIDEO_TS/VIDEO_TS.IFO")?;
        let bup_sector = find_sector(&udf, "VIDEO_TS/VIDEO_TS.BUP")?;
        let vts_ifo_sector = find_sector(&udf, "VIDEO_TS/VTS_01_0.IFO")?;
        let vts_vob_sector = find_sector(&udf, "VIDEO_TS/VTS_01_1.VOB")?;

        // The BUP after the gap that keeps it out of its IFO's ECC block.
        assert_eq!(
            bup_sector,
            ifo_sector
                .checked_add(2 + super::BUP_GAP_SECTORS)
                .ok_or_else(|| invalid("overflow"))?
        );
        assert_eq!(
            vts_ifo_sector,
            bup_sector
                .checked_add(2)
                .ok_or_else(|| invalid("overflow"))?
        );
        assert_eq!(
            vts_vob_sector,
            vts_ifo_sector
                .checked_add(1)
                .ok_or_else(|| invalid("overflow"))?
        );

        assert_eq!(
            read_test_bytes(&out, ifo_sector, ifo_bytes.len())?,
            ifo_bytes
        );
        assert_eq!(
            read_test_bytes(&out, bup_sector, bup_bytes.len())?,
            bup_bytes
        );
        assert_eq!(
            read_test_bytes(&out, vts_ifo_sector, vts_ifo_bytes.len())?,
            vts_ifo_bytes
        );
        assert_eq!(
            read_test_bytes(&out, vts_vob_sector, vts_vob_bytes.len())?,
            vts_vob_bytes
        );

        let anchor1 = read_test_sector(&out, 256)?;
        let anchor2 = read_test_sector(&out, report.sectors.saturating_sub(1))?;
        assert_eq!(tag_id_at(&anchor1, 0)?, 2);
        assert_eq!(tag_id_at(&anchor2, 0)?, 2);

        verify_vds_and_anchors(&out, report.sectors)?;
        verify_directories(&out)?;
        Ok(())
    }

    /// The ISO 9660 root holds VIDEO_TS alone (no AUDIO_TS on a DVD-Video disc); the UDF directories record their
    /// FIDs' size as their information length and the FIDs that identify them as their link count.
    fn verify_directories(out: &Path) -> Result<(), UdfError> {
        let u32_at = |b: &[u8], at: usize| -> Result<u32, UdfError> {
            Ok(u32::from_le_bytes(
                b.get(at..at + 4)
                    .and_then(|s| s.try_into().ok())
                    .ok_or_else(|| invalid("short"))?,
            ))
        };
        let root = read_test_sector(out, super::iso9660::ROOT_DIR_SECTOR)?;
        let mut names = Vec::new();
        let mut at = 0;
        while root[at] != 0 {
            let len = usize::from(root[at + 32]);
            names.push((
                root[at + 33..at + 33 + len].to_vec(),
                u32_at(&root, at + 2)?,
            ));
            at += usize::from(root[at]);
        }
        assert_eq!(
            names,
            vec![
                (vec![0], super::iso9660::ROOT_DIR_SECTOR),
                (vec![1], super::iso9660::ROOT_DIR_SECTOR),
                (b"VIDEO_TS".to_vec(), super::iso9660::VIDEO_DIR_SECTOR),
            ]
        );

        let lvid = read_test_sector(out, super::LVID_SECTOR)?;
        assert_eq!(u32_at(&lvid, 124)?, 2, "directories: the root and VIDEO_TS");

        // A directory FE: (link count, information length, FIDs' length, FIDs' sector).
        let start = super::PARTITION_START_BASE;
        // Descriptors in the partition carry their logical block number there as their tag location (ECMA-167
        // 4/7.2.1); Windows does not mount a UDF volume whose descriptors carry the image sector.
        let fe = |lbn: u32| -> Result<(u16, u64, u32, u32), UdfError> {
            let b = read_test_sector(out, start + lbn)?;
            assert_eq!(u32_at(&b, 12)?, lbn, "FE tag location");
            let lea = usize::try_from(u32_at(&b, 168)?).map_err(|_| invalid("L_EA"))?;
            Ok((
                u16::from_le_bytes([b[48], b[49]]),
                u64::from(u32_at(&b, 56)?),
                u32_at(&b, 176 + lea)? & 0x3fff_ffff,
                u32_at(&b, 176 + lea + 4)?,
            ))
        };
        let fsd = read_test_sector(out, start)?;
        assert_eq!(u32_at(&fsd, 12)?, 0, "FSD tag location");
        let (links, info, fids_len, fids_lbn) = fe(u32_at(&fsd, 404)?)?;
        assert_eq!((links, info), (2, u64::from(fids_len)), "root");
        // The root's FIDs: its parent, then VIDEO_TS.
        let fids = read_test_sector(out, start + fids_lbn)?;
        assert_eq!(u32_at(&fids, 12)?, fids_lbn, "FID tag location");
        let parent_len = (38 + usize::from(fids[19]) + 3) & !3;
        assert_eq!(&fids[parent_len + 38 + 1..parent_len + 38 + 9], b"VIDEO_TS");
        let (links, info, fids_len, _) = fe(u32_at(&fids, parent_len + 24)?)?;
        assert_eq!((links, info), (1, u64::from(fids_len)), "VIDEO_TS");
        assert!(info > 0);
        Ok(())
    }

    fn temp_dir(tag: &str) -> Result<PathBuf, UdfError> {
        let base = std::env::temp_dir();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = base.join(format!(
            "disccraft-udf-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).map_err(|e| io_error(&dir.to_string_lossy(), e))?;
        Ok(dir)
    }

    fn write_test_file(path: &Path, bytes: &[u8]) -> Result<(), UdfError> {
        let path_str = path.to_string_lossy().into_owned();
        let mut file = fs::File::create(path).map_err(|e| io_error(&path_str, e))?;
        file.write_all(bytes).map_err(|e| io_error(&path_str, e))?;
        Ok(())
    }

    fn read_test_bytes(path: &Path, sector: u32, len: usize) -> Result<Vec<u8>, UdfError> {
        let path_str = path.to_string_lossy().into_owned();
        let mut file = fs::File::open(path).map_err(|e| io_error(&path_str, e))?;
        let offset = sector as u64 * 2048;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| io_error(&path_str, e))?;
        let mut buf = vec![0u8; len];
        file.read_exact(&mut buf)
            .map_err(|e| io_error(&path_str, e))?;
        Ok(buf)
    }

    fn read_test_sector(path: &Path, sector: u32) -> Result<[u8; 2048], UdfError> {
        let path_str = path.to_string_lossy().into_owned();
        let mut file = fs::File::open(path).map_err(|e| io_error(&path_str, e))?;
        let offset = sector as u64 * 2048;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| io_error(&path_str, e))?;
        let mut buf = [0u8; 2048];
        file.read_exact(&mut buf)
            .map_err(|e| io_error(&path_str, e))?;
        Ok(buf)
    }

    fn find_sector(list: &[ListedFile], path: &str) -> Result<u32, UdfError> {
        list.iter()
            .find(|f| f.path == path)
            .map(|f| f.sector)
            .ok_or_else(|| invalid(format!("missing {path}")))
    }

    fn verify_vds_and_anchors(path: &Path, sectors: u32) -> Result<(), UdfError> {
        for sector in 32..38 {
            verify_descriptor_sector(path, sector)?;
        }
        for sector in 48..54 {
            verify_descriptor_sector(path, sector)?;
        }
        verify_descriptor_sector(path, 64)?;
        verify_descriptor_sector(path, 65)?;
        verify_descriptor_sector(path, 256)?;
        verify_descriptor_sector(path, sectors.saturating_sub(1))?;
        Ok(())
    }

    fn verify_descriptor_sector(path: &Path, sector: u32) -> Result<(), UdfError> {
        let buf = read_test_sector(path, sector)?;
        verify_tag_at(&buf, 0)
    }

    fn tag_id_at(buf: &[u8], off: usize) -> Result<u16, UdfError> {
        let mut a = [0u8; 2];
        a.copy_from_slice(
            buf.get(off..off.checked_add(2).ok_or_else(|| invalid("short"))?)
                .ok_or_else(|| invalid("short"))?,
        );
        Ok(u16::from_le_bytes(a))
    }

    fn verify_tag_at(buf: &[u8], off: usize) -> Result<(), UdfError> {
        let tag = buf
            .get(off..off.checked_add(16).ok_or_else(|| invalid("short"))?)
            .ok_or_else(|| invalid("short"))?;

        let crc_len = read_u16_test(tag, 10)? as usize;
        let body_start = off.checked_add(16).ok_or_else(|| invalid("overflow"))?;
        let body_end = body_start
            .checked_add(crc_len)
            .ok_or_else(|| invalid("overflow"))?;
        let body = buf
            .get(body_start..body_end)
            .ok_or_else(|| invalid("short"))?;

        let stored_crc = read_u16_test(tag, 8)?;
        if desc::crc_itu(body) != stored_crc {
            return Err(invalid("bad CRC"));
        }

        let mut sum = 0u32;
        for b in tag.get(0..4).ok_or_else(|| invalid("short"))? {
            sum = sum.wrapping_add(u32::from(*b));
        }
        for b in tag.get(5..16).ok_or_else(|| invalid("short"))? {
            sum = sum.wrapping_add(u32::from(*b));
        }

        let checksum = tag.get(4).copied().ok_or_else(|| invalid("short"))?;
        if checksum != (sum & 0xFF) as u8 {
            return Err(invalid("bad checksum"));
        }

        Ok(())
    }

    fn read_u16_test(buf: &[u8], off: usize) -> Result<u16, UdfError> {
        let mut a = [0u8; 2];
        a.copy_from_slice(
            buf.get(off..off.checked_add(2).ok_or_else(|| invalid("short"))?)
                .ok_or_else(|| invalid("short"))?,
        );
        Ok(u16::from_le_bytes(a))
    }

    /// Four small video files, as `roundtrip_inner` writes them.
    fn video_files(dir: &Path) -> Result<Vec<ImageFile>, UdfError> {
        let mut files = Vec::new();
        for (name, byte, len) in [
            ("VIDEO_TS.IFO", 0xAA_u8, 4096_usize),
            ("VIDEO_TS.BUP", 0xBB, 4096),
            ("VTS_01_0.IFO", 0xCC, 2048),
            ("VTS_01_1.VOB", 0xDD, 6244),
        ] {
            let source = dir.join(name);
            write_test_file(&source, &vec![byte; len])?;
            files.push(ImageFile {
                name: name.to_string(),
                source,
            });
        }
        Ok(files)
    }

    /// DVD-ROM content files under `dir/rom`: (path in the image, bytes), and the folders `folders`.
    fn rom_files(
        dir: &Path,
        content: &[(&str, Vec<u8>)],
        folders: &[&str],
    ) -> Result<super::TreeContent, UdfError> {
        let root = dir.join("rom");
        fs::create_dir_all(&root).map_err(|e| io_error("rom", e))?;
        let mut files = Vec::new();
        for (index, (path, bytes)) in content.iter().enumerate() {
            let source = root.join(format!("{index}.bin"));
            write_test_file(&source, bytes)?;
            files.push(crate::tree::TreeFile {
                path: (*path).to_string(),
                source,
            });
        }
        Ok(super::TreeContent {
            files,
            folders: folders.iter().map(|path| (*path).to_string()).collect(),
        })
    }

    /// M13.11: DVD-ROM content is in both file systems beside VIDEO_TS, with its own names in UDF (Japanese too)
    /// and 8.3 names in ISO 9660, its data intact, and the video files where they are without it.
    #[test]
    fn rom_content_is_beside_the_video() -> Result<(), UdfError> {
        let dir = temp_dir("rom")?;
        let result = rom_content_inner(&dir);
        fs::remove_dir_all(&dir).ok();
        result
    }

    fn rom_content_inner(dir: &Path) -> Result<(), UdfError> {
        let video_ts = video_files(dir)?;
        let content = [
            ("README.TXT", b"read me".to_vec()),
            ("Extras/Manual of the disc.pdf", vec![0x11_u8; 5000]),
            ("Extras/\u{65e5}\u{672c}\u{8a9e}.txt", vec![0x22_u8; 100]),
            ("Extras/Pictures/EMPTY.DAT", Vec::new()),
        ];
        // M6.791: the folders without files are there too, one of them in a folder that has some.
        let folders = [
            "Extras",
            "Extras/Nothing yet",
            "Projects/\u{7a7a}",
            "Saved games",
        ];
        let rom = rom_files(dir, &content, &folders)?;
        let plain = dir.join("plain.iso");
        let with_rom = dir.join("rom.iso");
        let _ = write_dvd_iso(&video_ts, "TEST", &plain, 0)?;
        let report = super::write_dvd_iso_with_rom(&video_ts, &rom, "TEST", &with_rom, 0)?;

        let udf = list_udf(&with_rom)?;
        let iso = list_iso9660(&with_rom)?;
        // The video files are where they are without the content.
        let video: Vec<&ListedFile> = udf
            .iter()
            .filter(|file| file.path.starts_with("VIDEO_TS/"))
            .collect();
        let plain_udf = list_udf(&plain)?;
        assert_eq!(video, plain_udf.iter().collect::<Vec<_>>());

        // UDF has the names as they are; ISO 9660 has them as 8.3 names at the same sectors (M6.690: a Japanese
        // name, which keeps nothing ISO 9660 can hold, is `FILE`, not a `_` for each character).
        for ((path, bytes), iso_path) in content.iter().zip([
            "README.TXT",
            "EXTRAS/MANUAL_O.PDF",
            "EXTRAS/FILE.TXT",
            "EXTRAS/PICTURES/EMPTY.DAT",
        ]) {
            let in_udf = udf
                .iter()
                .find(|file| file.path == *path)
                .ok_or_else(|| invalid(format!("{path} is not in UDF: {udf:?}")))?;
            let in_iso = iso
                .iter()
                .find(|file| file.path == iso_path)
                .ok_or_else(|| invalid(format!("{iso_path} is not in ISO 9660: {iso:?}")))?;
            assert_eq!(in_udf.size, bytes.len() as u64, "{path}");
            assert_eq!(in_iso.size, bytes.len() as u64, "{path}");
            if !bytes.is_empty() {
                assert_eq!(in_udf.sector, in_iso.sector, "{path}");
                assert_eq!(
                    &read_test_bytes(&with_rom, in_udf.sector, bytes.len())?,
                    bytes,
                    "{path}"
                );
                // After the video.
                assert!(video.iter().all(|file| file.sector < in_udf.sector));
            }
        }
        assert_eq!(udf.len(), 8);
        assert_eq!(iso.len(), 8);
        let source = crate::browse::ImageSource::open(std::slice::from_ref(&with_rom))?;
        let mut listed = crate::browse::list_all(&source)?.folders;
        listed.sort();
        assert_eq!(
            listed,
            [
                "Extras",
                "Extras/Nothing yet",
                "Extras/Pictures",
                "Projects",
                "Projects/\u{7a7a}",
                "Saved games",
                "VIDEO_TS",
            ]
        );

        // The volume counts its directories (the root and those) and files.
        let lvid = read_test_sector(&with_rom, super::LVID_SECTOR)?;
        let u32_at =
            |b: &[u8], at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
        assert_eq!(u32_at(&lvid, 120), 8, "files");
        assert_eq!(u32_at(&lvid, 124), 8, "directories");
        verify_vds_and_anchors(&with_rom, report.sectors)?;

        // The path table: root, the folders in the root, then those in EXTRAS (number 2) and PROJECTS (3).
        let table = read_test_sector(&with_rom, super::iso9660::PATH_TABLE_L_SECTOR)?;
        let mut rows = Vec::new();
        let mut at = 0;
        while table[at] != 0 {
            let len = usize::from(table[at]);
            rows.push((
                String::from_utf8_lossy(&table[at + 8..at + 8 + len]).into_owned(),
                u16::from_le_bytes([table[at + 6], table[at + 7]]),
            ));
            at += 8 + len + len % 2;
        }
        assert_eq!(
            rows,
            vec![
                ("\0".to_string(), 1),
                ("EXTRAS".to_string(), 1),
                ("PROJECTS".to_string(), 1),
                ("SAVED_GA".to_string(), 1),
                ("VIDEO_TS".to_string(), 1),
                ("NOTHING".to_string(), 2),
                ("PICTURES".to_string(), 2),
                ("DIR".to_string(), 3),
            ]
        );
        Ok(())
    }

    /// A root with more entries than its sector holds, and more folders than a path table sector holds: the ISO
    /// 9660 root directory and the path tables move behind the content, and everything is still found.
    #[test]
    fn a_large_rom_root_and_many_folders_still_read() -> Result<(), UdfError> {
        let dir = temp_dir("romlarge")?;
        let result = (|| {
            let video_ts = video_files(&dir)?;
            let mut content = Vec::new();
            for index in 0..70 {
                content.push((format!("FILE{index:04}.TXT"), vec![index as u8; 10]));
            }
            for index in 0..200 {
                content.push((format!("DIR{index:04}/A.TXT"), vec![1_u8; 3]));
            }
            let borrowed: Vec<(&str, Vec<u8>)> = content
                .iter()
                .map(|(path, bytes)| (path.as_str(), bytes.clone()))
                .collect();
            let rom = rom_files(&dir, &borrowed, &[])?;
            let out = dir.join("large.iso");
            let report = super::write_dvd_iso_with_rom(&video_ts, &rom, "TEST", &out, 0)?;
            let udf = list_udf(&out)?;
            let iso = list_iso9660(&out)?;
            assert_eq!(udf.len(), 4 + 270);
            // Every name is an 8.3 name already: the two file systems list the same.
            assert_eq!(udf, iso);
            let pvd = read_test_sector(&out, 16)?;
            let u32_at =
                |b: &[u8], at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
            let (root, path_l) = (u32_at(&pvd, 158), u32_at(&pvd, 140));
            assert!(root > super::iso9660::VIDEO_DIR_SECTOR && root < report.sectors);
            assert!(path_l > super::iso9660::VIDEO_DIR_SECTOR && path_l < report.sectors);
            // The moved table starts with the root, which is where the volume descriptor says.
            let table = read_test_sector(&out, path_l)?;
            assert_eq!((table[0], u32_at(&table, 2)), (1, root));
            verify_vds_and_anchors(&out, report.sectors)?;
            Ok(())
        })();
        fs::remove_dir_all(&dir).ok();
        result
    }
}
