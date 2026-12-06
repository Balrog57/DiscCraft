//! Read back file listings from disc images: through ISO 9660, and through UDF with [`crate::browse`] (M6.637: one
//! UDF reader for the listings and for reading files, its descriptor tags checked).

use crate::image::UdfError;
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub use crate::image::UdfError as Error;

const SECTOR_SIZE: u64 = 2048;
const SECTOR_SIZE_USIZE: usize = 2048;
const MAX_READ_BYTES: usize = 64 * 1024 * 1024;

const ISO_PVD_ROOT_RECORD_OFFSET: usize = 156;
const ISO_DIR_RECORD_EXTENT_OFFSET: usize = 2;
const ISO_DIR_RECORD_SIZE_OFFSET: usize = 10;
const ISO_DIR_RECORD_FLAGS_OFFSET: usize = 25;
const ISO_DIR_RECORD_NAME_LEN_OFFSET: usize = 32;
const ISO_DIR_RECORD_NAME_OFFSET: usize = 33;
const ISO_DIR_RECORD_MIN_LEN: usize = 33;

/// A file found in an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedFile {
    /// Slash-separated path, for example `VIDEO_TS/VIDEO_TS.IFO`.
    pub path: String,
    /// Absolute sector containing the first byte of file data.
    pub sector: u32,
    /// Information length in bytes.
    pub size: u64,
}

/// List files through the UDF metadata (1.02 to 2.50: [`crate::browse`], M6.637), each with the sector its data starts
/// at (an empty file: its file entry's), sorted by path.
///
/// # Errors
///
/// When the image cannot be read or is not UDF as ECMA-167 has it.
pub fn list_udf(image: &Path) -> Result<Vec<ListedFile>, UdfError> {
    let source = crate::browse::ImageSource::open(&[image.to_path_buf()])?;
    let mut list = crate::browse::list_files(&source)?
        .into_iter()
        .map(|file| {
            Ok(ListedFile {
                sector: u32::try_from(file.first_sector())
                    .map_err(|_| invalid("sector too large"))?,
                size: file.size,
                path: file.path,
            })
        })
        .collect::<Result<Vec<_>, UdfError>>()?;
    list.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(list)
}

/// List files through the ISO 9660 metadata.
pub fn list_iso9660(image: &Path) -> Result<Vec<ListedFile>, UdfError> {
    let path = image.to_string_lossy().into_owned();
    let mut file = File::open(image).map_err(|e| io_error(&path, e))?;
    let sectors = file_sectors(&mut file, &path)?;

    if sectors <= 16 {
        return Err(invalid("image too small for PVD"));
    }

    let pvd = read_sector(&mut file, 16, &path)?;
    verify_pvd(&pvd)?;

    let root_extent = read_u32(
        &pvd,
        ISO_PVD_ROOT_RECORD_OFFSET
            .checked_add(ISO_DIR_RECORD_EXTENT_OFFSET)
            .ok_or_else(|| invalid("short PVD"))?,
    )
    .ok_or_else(|| invalid("short PVD"))?;
    let root_size = u64::from(
        read_u32(
            &pvd,
            ISO_PVD_ROOT_RECORD_OFFSET
                .checked_add(ISO_DIR_RECORD_SIZE_OFFSET)
                .ok_or_else(|| invalid("short PVD"))?,
        )
        .ok_or_else(|| invalid("short PVD"))?,
    );

    let mut reader = IsoReader {
        file: &mut file,
        sectors,
        path: &path,
    };

    let mut list = Vec::new();
    let mut visited = HashSet::new();
    reader.visit_directory(
        String::new(),
        root_extent,
        root_size,
        &mut visited,
        &mut list,
    )?;
    list.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(list)
}

struct IsoReader<'a> {
    file: &'a mut File,
    sectors: u64,
    path: &'a str,
}

impl IsoReader<'_> {
    #[allow(clippy::cognitive_complexity)]
    fn visit_directory(
        &mut self,
        prefix: String,
        extent: u32,
        size: u64,
        visited: &mut HashSet<u32>,
        list: &mut Vec<ListedFile>,
    ) -> Result<(), UdfError> {
        if size == 0 {
            return Ok(());
        }
        if !visited.insert(extent) {
            return Ok(());
        }

        check_iso_extent(extent, size, self.sectors)?;
        let len = usize::try_from(size).map_err(|_| invalid("directory too large"))?;
        let data = read_bytes(self.file, extent as u64, len, self.sectors, self.path)?;

        let mut off = 0usize;
        while off < data.len() {
            let rec_len = match read_u8(&data, off) {
                Some(v) => usize::from(v),
                None => break,
            };

            if rec_len == 0 {
                off = next_sector(off);
                continue;
            }
            if rec_len < ISO_DIR_RECORD_MIN_LEN {
                off = next_sector(off);
                continue;
            }

            let rec_end = off
                .checked_add(rec_len)
                .ok_or_else(|| invalid("record overflow"))?;
            if rec_end > data.len() {
                return Err(invalid("record out of range"));
            }

            let child_extent = read_u32(
                &data,
                off.checked_add(ISO_DIR_RECORD_EXTENT_OFFSET)
                    .ok_or_else(|| invalid("short"))?,
            )
            .ok_or_else(|| invalid("short"))?;
            let child_size = u64::from(
                read_u32(
                    &data,
                    off.checked_add(ISO_DIR_RECORD_SIZE_OFFSET)
                        .ok_or_else(|| invalid("short"))?,
                )
                .ok_or_else(|| invalid("short"))?,
            );
            let flags = read_u8(
                &data,
                off.checked_add(ISO_DIR_RECORD_FLAGS_OFFSET)
                    .ok_or_else(|| invalid("short"))?,
            )
            .ok_or_else(|| invalid("short"))?;
            let name_len_raw = usize::from(
                read_u8(
                    &data,
                    off.checked_add(ISO_DIR_RECORD_NAME_LEN_OFFSET)
                        .ok_or_else(|| invalid("short"))?,
                )
                .ok_or_else(|| invalid("short"))?,
            );

            let max_name = rec_len.saturating_sub(ISO_DIR_RECORD_NAME_OFFSET);
            let name_len = name_len_raw.min(max_name);

            let name_start = off
                .checked_add(ISO_DIR_RECORD_NAME_OFFSET)
                .ok_or_else(|| invalid("overflow"))?;
            let name_end = name_start
                .checked_add(name_len)
                .ok_or_else(|| invalid("overflow"))?;
            let name_bytes = data
                .get(name_start..name_end)
                .ok_or_else(|| invalid("short"))?;

            if name_len == 1 {
                let skip = matches!(name_bytes.first().copied(), Some(0 | 1));
                if skip {
                    off = rec_end;
                    continue;
                }
            }

            let mut name = String::from_utf8_lossy(name_bytes).into_owned();
            if let Some(stripped) = name.strip_suffix(";1") {
                name = stripped.to_string();
            }
            // A file without an extension is recorded `NAME.;1` (ECMA-119 7.5.1): list it as `NAME`.
            if flags & 0x02 == 0
                && let Some(stripped) = name.strip_suffix('.')
            {
                name = stripped.to_string();
            }
            let name = safe_path_name(&name);
            if name.is_empty() {
                off = rec_end;
                continue;
            }

            if flags & 0x02 != 0 {
                let child_prefix = format!("{prefix}{name}/");
                self.visit_directory(child_prefix, child_extent, child_size, visited, list)?;
            } else {
                check_iso_extent(child_extent, child_size, self.sectors)?;
                list.push(ListedFile {
                    path: format!("{prefix}{name}"),
                    sector: child_extent,
                    size: child_size,
                });
            }

            off = rec_end;
        }

        Ok(())
    }
}

fn verify_pvd(buf: &[u8]) -> Result<(), UdfError> {
    let typ = read_u8(buf, 0).ok_or_else(|| invalid("short PVD"))?;
    if typ != 1 {
        return Err(invalid("bad PVD type"));
    }
    let id = buf.get(1..6).ok_or_else(|| invalid("short PVD"))?;
    if id != b"CD001" {
        return Err(invalid("bad PVD id"));
    }
    let ver = read_u8(buf, 6).ok_or_else(|| invalid("short PVD"))?;
    if ver != 1 {
        return Err(invalid("bad PVD version"));
    }
    Ok(())
}

fn read_sector(file: &mut File, sector: u64, path: &str) -> Result<[u8; 2048], UdfError> {
    let offset = checked_mul_u64(sector, SECTOR_SIZE, "sector offset")?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| io_error(path, e))?;
    let mut buf = [0u8; 2048];
    file.read_exact(&mut buf).map_err(|e| io_error(path, e))?;
    Ok(buf)
}

fn read_bytes(
    file: &mut File,
    sector: u64,
    len: usize,
    sectors: u64,
    path: &str,
) -> Result<Vec<u8>, UdfError> {
    if len == 0 {
        return Ok(Vec::new());
    }
    if len > MAX_READ_BYTES {
        return Err(invalid("read too large"));
    }

    let offset = checked_mul_u64(sector, SECTOR_SIZE, "sector offset")?;
    let len_u64 = u64::try_from(len).map_err(|_| invalid("read overflow"))?;
    let end = offset
        .checked_add(len_u64)
        .ok_or_else(|| invalid("read overflow"))?;
    let file_len = checked_mul_u64(sectors, SECTOR_SIZE, "file length")?;
    if end > file_len {
        return Err(invalid("read out of range"));
    }

    file.seek(SeekFrom::Start(offset))
        .map_err(|e| io_error(path, e))?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf).map_err(|e| io_error(path, e))?;
    Ok(buf)
}

fn file_sectors(file: &mut File, path: &str) -> Result<u64, UdfError> {
    let meta = file.metadata().map_err(|e| io_error(path, e))?;
    Ok(meta.len() / SECTOR_SIZE)
}

fn check_iso_extent(extent: u32, size: u64, sectors: u64) -> Result<(), UdfError> {
    if u64::from(extent) >= sectors {
        return Err(invalid("ISO extent out of range"));
    }
    let needed = size.div_ceil(SECTOR_SIZE);
    let end = checked_add_u64(u64::from(extent), needed, "ISO extent end")?;
    if end > sectors {
        return Err(invalid("ISO extent out of range"));
    }
    Ok(())
}

fn safe_path_name(name: &str) -> String {
    name.chars()
        .map(|c| if c == '/' { '_' } else { c })
        .collect()
}

fn next_sector(off: usize) -> usize {
    let sector = SECTOR_SIZE_USIZE;
    ((off / sector).saturating_add(1)).saturating_mul(sector)
}

fn read_u8(buf: &[u8], off: usize) -> Option<u8> {
    buf.get(off).copied()
}

fn read_u32(buf: &[u8], off: usize) -> Option<u32> {
    let end = off.checked_add(4)?;
    let s = buf.get(off..end)?;
    let mut a = [0u8; 4];
    a.copy_from_slice(s);
    Some(u32::from_le_bytes(a))
}

fn checked_add_u64(a: u64, b: u64, what: &str) -> Result<u64, UdfError> {
    a.checked_add(b)
        .ok_or_else(|| invalid(format!("{what} overflow")))
}

fn checked_mul_u64(a: u64, b: u64, what: &str) -> Result<u64, UdfError> {
    a.checked_mul(b)
        .ok_or_else(|| invalid(format!("{what} overflow")))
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
