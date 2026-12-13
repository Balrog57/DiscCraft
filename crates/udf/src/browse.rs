//! Reading the files of a UDF disc image (M6.631): the preview plays a built disc image (DVD: UDF 1.02 bridge;
//! Blu-ray: UDF 2.50 with a metadata partition) without taking its files out.
//!
//! From ECMA-167 3rd edition (3/10 volume structure, 4/14 file structure) and OSTA UDF 2.50 (2.2.10 partition maps,
//! 2.2.13 the metadata partition): the anchor at sector 256 points at the main volume descriptor sequence; its
//! partition descriptors give where each partition starts, its logical volume descriptor the partition maps (type 1
//! a physical partition, type 2 `*UDF Metadata Partition`, whose blocks are those of the metadata file) and where the
//! file set descriptor is. From the root directory's (extended) file entry the directories are walked through their
//! file identifier descriptors. A file entry's allocation descriptors are short_ad (in the entry's own partition),
//! long_ad (any partition) or the data itself (embedded).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::image::UdfError;

const SECTOR: u64 = 2048;
const SECTOR_USIZE: usize = 2048;
/// Where the anchor volume descriptor pointer is (ECMA-167 3/8.4.2.1).
const ANCHOR_SECTOR: u64 = 256;
/// The most descriptors of a volume descriptor sequence looked at.
const MAX_VDS_SECTORS: u32 = 64;
/// The most files and folders listed.
const MAX_ENTRIES: usize = 200_000;
/// The deepest folder walked into.
const MAX_DEPTH: usize = 32;
/// The most bytes of a folder's identifiers read.
const MAX_DIRECTORY_BYTES: u64 = 64 * 1024 * 1024;
/// The most bytes of folders' identifiers one listing reads, both copies of the metadata together, a folder counting
/// at least a sector (M6.706).
const MAX_LISTING_BYTES: u64 = 256 * 1024 * 1024;
/// The most bytes one read returns.
const MAX_READ: usize = 256 * 1024 * 1024;

const TAG_ANCHOR: u16 = 2;
const TAG_PARTITION: u16 = 5;
const TAG_LOGICAL_VOLUME: u16 = 6;
const TAG_TERMINATING: u16 = 8;
const TAG_FILE_SET: u16 = 256;
const TAG_FILE_IDENTIFIER: u16 = 257;
const TAG_FILE_ENTRY: u16 = 261;
const TAG_EXTENDED_FILE_ENTRY: u16 = 266;

/// A disc image's bytes: one file, or several one after another (a DDP image of two layers).
#[derive(Clone, Debug)]
pub struct ImageSource {
    parts: Vec<(PathBuf, u64)>,
}

impl ImageSource {
    /// The image made of the files `parts`, in order.
    ///
    /// # Errors
    ///
    /// When a part cannot be read.
    pub fn open(parts: &[PathBuf]) -> Result<Self, UdfError> {
        let mut out = Vec::with_capacity(parts.len());
        for part in parts {
            let len = std::fs::metadata(part)
                .map_err(|error| io_error(part, &error))?
                .len();
            out.push((part.clone(), len));
        }
        if out.is_empty() {
            return Err(invalid("no image file"));
        }
        Ok(Self { parts: out })
    }

    /// The image's bytes.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.parts
            .iter()
            .fold(0_u64, |sum, (_, len)| sum.saturating_add(*len))
    }

    /// Whether the image has no bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What is said when `what` of the disc goes on to the image's byte `end`, past its last (M6.904).
    fn cut_short(&self, what: &str, end: u64) -> UdfError {
        invalid(format!(
            "it is cut short or damaged: it has {} bytes, and {what} goes on to byte {end}",
            self.len()
        ))
    }

    /// Fills `buf` from the image's byte `offset` on.
    ///
    /// # Errors
    ///
    /// When the bytes are past the image's end or cannot be read.
    pub fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), UdfError> {
        let wanted = u64::try_from(buf.len()).map_err(|_| invalid("read too large"))?;
        let end = offset
            .checked_add(wanted)
            .ok_or_else(|| invalid("read past the end"))?;
        if end > self.len() {
            return Err(self.cut_short("what is read", end));
        }
        let mut filled = 0_usize;
        let mut start = 0_u64;
        for (path, len) in &self.parts {
            let part_end = start.saturating_add(*len);
            let at = offset.saturating_add(u64::try_from(filled).unwrap_or(u64::MAX));
            if filled < buf.len() && at < part_end {
                let take = usize::try_from(part_end - at)
                    .unwrap_or(usize::MAX)
                    .min(buf.len() - filled);
                let mut file = File::open(path).map_err(|error| io_error(path, &error))?;
                file.seek(SeekFrom::Start(at - start))
                    .map_err(|error| io_error(path, &error))?;
                let slice = buf
                    .get_mut(filled..filled + take)
                    .ok_or_else(|| invalid("read out of range"))?;
                file.read_exact(slice)
                    .map_err(|error| io_error(path, &error))?;
                filled += take;
            }
            start = part_end;
        }
        Ok(())
    }

    fn sector(&self, sector: u64) -> Result<Vec<u8>, UdfError> {
        let mut buf = vec![0_u8; SECTOR_USIZE];
        self.read_at(
            sector
                .checked_mul(SECTOR)
                .ok_or_else(|| invalid("sector out of range"))?,
            &mut buf,
        )?;
        Ok(buf)
    }
}

/// A stretch of a file's data: where it is in the image and how long, or `None` where the file has no recorded data
/// (it reads as zeros); or the data itself, for a file embedded in its entry.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
    At { byte: u64, len: u64 },
    Zeros(u64),
    Embedded(Vec<u8>),
}

/// A file of an image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscFile {
    /// Its path from the image's root, `/` between the names (`BDMV/index.bdmv`).
    pub path: String,
    /// Its bytes.
    pub size: u64,
    /// When it was last changed, as its entry says (UNIX seconds, M6.902); `None` when the entry has no date.
    pub modified: Option<i64>,
    pieces: Vec<Piece>,
    /// The image sector of its (extended) file entry.
    entry_sector: u64,
}

impl DiscFile {
    /// The image sector where its data starts; for a file with no recorded data (empty, or kept inside its entry),
    /// its entry's sector.
    #[must_use]
    pub fn first_sector(&self) -> u64 {
        self.pieces
            .iter()
            .find_map(|piece| match piece {
                Piece::At { byte, len } if *len > 0 => Some(byte / SECTOR),
                _ => None,
            })
            .unwrap_or(self.entry_sector)
    }

    /// `len` bytes of the file from its byte `offset` on (fewer at its end).
    ///
    /// # Errors
    ///
    /// When the image cannot be read, or more than 256 MiB are asked for.
    pub fn read(&self, image: &ImageSource, offset: u64, len: usize) -> Result<Vec<u8>, UdfError> {
        if len > MAX_READ {
            return Err(invalid("read too large"));
        }
        let left = self.size.saturating_sub(offset);
        let len = usize::try_from(left).unwrap_or(usize::MAX).min(len);
        let mut out = Vec::with_capacity(len);
        let mut start = 0_u64;
        for piece in &self.pieces {
            if out.len() >= len {
                break;
            }
            let piece_len = match piece {
                Piece::At { len, .. } | Piece::Zeros(len) => *len,
                Piece::Embedded(data) => u64::try_from(data.len()).unwrap_or(u64::MAX),
            };
            let piece_end = start.saturating_add(piece_len);
            let at = offset.saturating_add(u64::try_from(out.len()).unwrap_or(u64::MAX));
            if at < piece_end {
                let inside = at - start;
                let take = usize::try_from(piece_end - at)
                    .unwrap_or(usize::MAX)
                    .min(len - out.len());
                read_piece(image, piece, inside, take, &mut out)?;
            }
            start = piece_end;
        }
        Ok(out)
    }

    /// The whole file, when it has at most `limit` bytes.
    ///
    /// # Errors
    ///
    /// When it is larger, or the image cannot be read.
    pub fn read_all(&self, image: &ImageSource, limit: u64) -> Result<Vec<u8>, UdfError> {
        if self.size > limit {
            return Err(invalid(format!("{}: larger than {limit} bytes", self.path)));
        }
        self.read(image, 0, usize::try_from(self.size).unwrap_or(usize::MAX))
    }
}

/// Appends `take` bytes of `piece` from its byte `inside` on to `out`.
fn read_piece(
    image: &ImageSource,
    piece: &Piece,
    inside: u64,
    take: usize,
    out: &mut Vec<u8>,
) -> Result<(), UdfError> {
    match piece {
        Piece::At { byte, .. } => {
            let mut buf = vec![0_u8; take];
            image.read_at(byte.saturating_add(inside), &mut buf)?;
            out.extend_from_slice(&buf);
        }
        Piece::Zeros(_) => out.resize(out.len() + take, 0),
        Piece::Embedded(data) => {
            let from = usize::try_from(inside).unwrap_or(usize::MAX);
            let slice = data
                .get(from..from.saturating_add(take))
                .ok_or_else(|| invalid("embedded data out of range"))?;
            out.extend_from_slice(slice);
        }
    }
    Ok(())
}

/// How a partition reference reaches the image.
#[derive(Clone, Debug)]
enum Partition {
    /// A physical partition starting at this sector.
    Physical(u64),
    /// A metadata partition: its blocks in order, as stretches of image sectors (start, blocks).
    Metadata(Vec<(u64, u64)>),
}

/// The volume: its partitions by reference number, and where the file set descriptor is.
struct Volume {
    partitions: Vec<Partition>,
    file_set: (u16, u32),
    /// Whether it has a metadata partition (whose mirror can be read instead).
    has_metadata: bool,
}

/// Which copy of a metadata partition is read: the metadata file's, or its mirror's (UDF 2.50 2.2.13.1).
#[derive(Clone, Copy, PartialEq, Eq)]
enum MetadataCopy {
    Main,
    Mirror,
}

impl Volume {
    /// The image sector of logical block `block` of partition `reference`.
    fn sector(&self, reference: u16, block: u32) -> Result<u64, UdfError> {
        match self.partitions.get(usize::from(reference)) {
            Some(Partition::Physical(start)) => Ok(start.saturating_add(u64::from(block))),
            Some(Partition::Metadata(stretches)) => {
                let mut left = u64::from(block);
                for (start, blocks) in stretches {
                    if left < *blocks {
                        return Ok(start.saturating_add(left));
                    }
                    left -= blocks;
                }
                Err(invalid("block past the metadata partition"))
            }
            None => Err(invalid(format!("no partition {reference}"))),
        }
    }
}

/// What an image holds.
#[derive(Debug, Clone, Default)]
pub struct Listing {
    /// Its files.
    pub files: Vec<DiscFile>,
    /// Its folders (paths as a file's, the root not among them), those without files too.
    pub folders: Vec<String>,
}

/// Lists the files of the UDF image `image` (every folder walked, the folders themselves not listed).
///
/// # Errors
///
/// When the image cannot be read or is not UDF as ECMA-167 has it.
pub fn list_files(image: &ImageSource) -> Result<Vec<DiscFile>, UdfError> {
    list_all(image).map(|listing| listing.files)
}

/// Lists the files and the folders of the UDF image `image`.
///
/// # Errors
///
/// As [`list_files`].
pub fn list_all(image: &ImageSource) -> Result<Listing, UdfError> {
    list_within(image, MAX_LISTING_BYTES)
}

/// [`list_all`], reading at most `budget` bytes of folders' identifiers. M6.706: when the metadata partition's
/// main copy cannot be listed, the listing is made again from its mirror (UDF 2.50 2.2.13: the same folders and
/// entries, kept for this), within what is left of the budget; when that fails too, the error is the main copy's,
/// or the mirror's when the image could not be read.
fn list_within(image: &ImageSource, budget: u64) -> Result<Listing, UdfError> {
    let mut budget = budget;
    let main_error = match read_volume(image, MetadataCopy::Main)
        .and_then(|volume| list_volume(image, &volume, &mut budget))
    {
        Ok(listing) => return Ok(listing),
        Err(error) => error,
    };
    match read_volume(image, MetadataCopy::Mirror) {
        Ok(volume) if volume.has_metadata => {
            list_volume(image, &volume, &mut budget).map_err(|error| match error {
                UdfError::Io { .. } => error,
                _ => main_error,
            })
        }
        _ => Err(main_error),
    }
}

/// The files and folders of `volume`, its folders' identifiers counted against `budget`.
fn list_volume(
    image: &ImageSource,
    volume: &Volume,
    budget: &mut u64,
) -> Result<Listing, UdfError> {
    let (reference, block) = volume.file_set;
    let fsd = image.sector(volume.sector(reference, block)?)?;
    expect_tag(&fsd, TAG_FILE_SET, "file set descriptor")?;
    verify_tag(&fsd, 0)?;
    let root = long_ad(&fsd, 400)?;
    let mut walk = Walk {
        image,
        volume,
        listing: Listing::default(),
        seen: std::collections::HashSet::new(),
        budget,
    };
    walk.folder((root.reference, root.block), "", 0)?;
    Ok(walk.listing)
}

/// The image's anchor, volume descriptors and partition maps, a metadata partition through its `copy`.
fn read_volume(image: &ImageSource, copy: MetadataCopy) -> Result<Volume, UdfError> {
    let anchor = image.sector(ANCHOR_SECTOR)?;
    expect_tag(&anchor, TAG_ANCHOR, "anchor volume descriptor pointer")?;
    verify_tag(&anchor, 0)?;
    let vds_bytes = u32_at(&anchor, 16)?;
    let vds_start = u64::from(u32_at(&anchor, 20)?);
    let sectors = (vds_bytes / 2048).min(MAX_VDS_SECTORS);
    let mut physical: Vec<(u16, u64)> = Vec::new();
    let mut logical = None;
    for index in 0..u64::from(sectors) {
        let descriptor = image.sector(vds_start.saturating_add(index))?;
        let tag = u16_at(&descriptor, 0)?;
        if matches!(tag, TAG_PARTITION | TAG_LOGICAL_VOLUME | TAG_TERMINATING) {
            verify_tag(&descriptor, 0)?;
        }
        match tag {
            TAG_PARTITION => {
                physical.push((
                    u16_at(&descriptor, 22)?,
                    u64::from(u32_at(&descriptor, 188)?),
                ));
            }
            TAG_LOGICAL_VOLUME => logical = Some(descriptor),
            TAG_TERMINATING => break,
            _ => {}
        }
    }
    let logical = logical.ok_or_else(|| invalid("no logical volume descriptor"))?;
    let file_set = long_ad(&logical, 248)?;
    let maps = partition_maps(&logical)?;
    let mut partitions = Vec::with_capacity(maps.len());
    for map in &maps {
        let start = |number: u16| {
            physical
                .iter()
                .find(|(found, _)| *found == number)
                .map(|(_, start)| *start)
                .ok_or_else(|| invalid(format!("no partition descriptor {number}")))
        };
        partitions.push(match map {
            Map::Physical(number) => Partition::Physical(start(*number)?),
            Map::Metadata {
                number,
                file,
                mirror,
            } => {
                let base = start(*number)?;
                let entry = match copy {
                    MetadataCopy::Main => *file,
                    MetadataCopy::Mirror => *mirror,
                };
                Partition::Metadata(metadata_stretches(image, base, entry)?)
            }
        });
    }
    Ok(Volume {
        has_metadata: maps.iter().any(|map| matches!(map, Map::Metadata { .. })),
        partitions,
        file_set: (file_set.reference, file_set.block),
    })
}

/// A partition map of the logical volume descriptor.
enum Map {
    Physical(u16),
    /// The physical partition it is in, and the blocks there of the metadata file's and its mirror's entries.
    Metadata {
        number: u16,
        file: u32,
        mirror: u32,
    },
}

/// The partition maps (ECMA-167 3/10.7; UDF 2.50 2.2.10).
fn partition_maps(logical: &[u8]) -> Result<Vec<Map>, UdfError> {
    let count = u32_at(logical, 268)?;
    let mut at = 440_usize;
    let mut maps = Vec::new();
    for _ in 0..count.min(64) {
        let kind = byte_at(logical, at)?;
        let len = usize::from(byte_at(logical, at + 1)?);
        if len == 0 {
            return Err(invalid("empty partition map"));
        }
        match kind {
            1 => maps.push(Map::Physical(u16_at(logical, at + 4)?)),
            2 => {
                let identifier = logical
                    .get(at + 5..at + 28)
                    .ok_or_else(|| invalid("partition map out of range"))?;
                if !identifier.starts_with(b"*UDF Metadata Partition") {
                    return Err(invalid(
                        "a partition map of a kind not read (virtual or sparable)",
                    ));
                }
                maps.push(Map::Metadata {
                    number: u16_at(logical, at + 38)?,
                    file: u32_at(logical, at + 40)?,
                    mirror: u32_at(logical, at + 44)?,
                });
            }
            other => return Err(invalid(format!("partition map type {other}"))),
        }
        at += len;
    }
    Ok(maps)
}

/// Where the blocks of the metadata partition are: the extents of the metadata file, whose entry is at block `file`
/// of the physical partition starting at `base`.
fn metadata_stretches(
    image: &ImageSource,
    base: u64,
    file: u32,
) -> Result<Vec<(u64, u64)>, UdfError> {
    let entry = image.sector(base.saturating_add(u64::from(file)))?;
    let parsed = parse_entry(&entry)?;
    let mut stretches = Vec::new();
    for extent in parsed.extents {
        match extent {
            Extent::Recorded {
                reference: None,
                block,
                bytes,
            } => {
                let blocks = u64::from(bytes).div_ceil(SECTOR);
                stretches.push((base.saturating_add(u64::from(block)), blocks));
            }
            _ => return Err(invalid("a metadata file not recorded in its partition")),
        }
    }
    Ok(stretches)
}

/// An allocation descriptor of a file entry.
#[derive(Clone, Debug)]
enum Extent {
    /// Recorded data at `block` of partition `reference` (`None`: the entry's own).
    Recorded {
        reference: Option<u16>,
        block: u32,
        bytes: u32,
    },
    /// Bytes not recorded: they read as zeros.
    Unrecorded(u32),
    /// The data in the entry itself.
    Embedded(Vec<u8>),
}

/// A (extended) file entry: the file's length and allocation.
struct Entry {
    size: u64,
    /// Its Modification Date and Time.
    modified: Option<i64>,
    extents: Vec<Extent>,
}

/// Reads a file entry (ECMA-167 4/14.9) or an extended file entry (4/14.17).
fn parse_entry(entry: &[u8]) -> Result<Entry, UdfError> {
    let (ea_len_at, ads_from, modified_at) = match u16_at(entry, 0)? {
        TAG_FILE_ENTRY => (168, 176, 84),
        TAG_EXTENDED_FILE_ENTRY => (208, 216, 92),
        other => {
            return Err(invalid(format!(
                "tag {other} where a file entry was expected"
            )));
        }
    };
    verify_tag(entry, 0)?;
    let flags = u16_at(entry, 34)?;
    let size = u64_at(entry, 56)?;
    let ea_len = usize::try_from(u32_at(entry, ea_len_at)?).unwrap_or(usize::MAX);
    let ad_len = usize::try_from(u32_at(entry, ea_len_at + 4)?).unwrap_or(usize::MAX);
    let start = ads_from + ea_len.min(SECTOR_USIZE);
    let ads = entry
        .get(start..start.saturating_add(ad_len))
        .ok_or_else(|| invalid("allocation descriptors out of range"))?;
    let extents = match flags & 7 {
        0 => descriptors(ads, 8, |ad| Ok((None, u32_at(ad, 4)?)))?,
        1 => descriptors(ads, 16, |ad| Ok((Some(u16_at(ad, 8)?), u32_at(ad, 4)?)))?,
        3 => vec![Extent::Embedded(ads.to_vec())],
        other => return Err(invalid(format!("allocation descriptors of type {other}"))),
    };
    Ok(Entry {
        size,
        modified: entry
            .get(modified_at..)
            .and_then(crate::desc::read_timestamp),
        extents,
    })
}

/// The short_ad or long_ad of `ads`, each `step` bytes, its place read by `place`.
fn descriptors(
    ads: &[u8],
    step: usize,
    place: impl Fn(&[u8]) -> Result<(Option<u16>, u32), UdfError>,
) -> Result<Vec<Extent>, UdfError> {
    let mut extents = Vec::new();
    for ad in ads.chunks_exact(step) {
        let length = u32_at(ad, 0)?;
        let bytes = length & 0x3FFF_FFFF;
        if bytes == 0 {
            break;
        }
        match length >> 30 {
            0 => {
                let (reference, block) = place(ad)?;
                extents.push(Extent::Recorded {
                    reference,
                    block,
                    bytes,
                });
            }
            1 | 2 => extents.push(Extent::Unrecorded(bytes)),
            _ => return Err(invalid("allocation descriptors continued elsewhere")),
        }
    }
    Ok(extents)
}

/// A long_ad (ECMA-167 4/14.14.2) in a descriptor.
struct LongAd {
    block: u32,
    reference: u16,
}

fn long_ad(buf: &[u8], at: usize) -> Result<LongAd, UdfError> {
    Ok(LongAd {
        block: u32_at(buf, at + 4)?,
        reference: u16_at(buf, at + 8)?,
    })
}

/// The walk through the folders.
struct Walk<'a> {
    image: &'a ImageSource,
    volume: &'a Volume,
    listing: Listing,
    /// The entries walked into (a folder that holds itself is not walked again).
    seen: std::collections::HashSet<(u16, u32)>,
    /// What is left of the bytes of folders' identifiers the listing may read.
    budget: &'a mut u64,
}

impl Walk<'_> {
    /// The entry at `icb` (a partition and a block), and its image sector.
    fn entry(&self, (reference, block): (u16, u32)) -> Result<(Entry, u64), UdfError> {
        let at = self.volume.sector(reference, block)?;
        let sector = self.image.sector(at)?;
        Ok((parse_entry(&sector)?, at))
    }

    /// Where the data of `path`, of the entry `entry`, is in the image.
    fn pieces(&self, path: &str, entry: &Entry, reference: u16) -> Result<Vec<Piece>, UdfError> {
        let mut pieces = Vec::with_capacity(entry.extents.len());
        let mut left = entry.size;
        for extent in &entry.extents {
            if left == 0 {
                break;
            }
            match extent {
                Extent::Recorded {
                    reference: own,
                    block,
                    bytes,
                } => {
                    let len = u64::from(*bytes).min(left);
                    let sector = self.volume.sector(own.unwrap_or(reference), *block)?;
                    let end = sector.saturating_mul(SECTOR).saturating_add(len);
                    if end > self.image.len() {
                        return Err(self.image.cut_short(path, end));
                    }
                    pieces.push(Piece::At {
                        byte: sector.saturating_mul(SECTOR),
                        len,
                    });
                    left -= len;
                }
                Extent::Unrecorded(bytes) => {
                    let len = u64::from(*bytes).min(left);
                    pieces.push(Piece::Zeros(len));
                    left -= len;
                }
                Extent::Embedded(data) => {
                    let len = usize::try_from(left).unwrap_or(usize::MAX).min(data.len());
                    pieces.push(Piece::Embedded(
                        data.get(..len).unwrap_or_default().to_vec(),
                    ));
                    left = 0;
                }
            }
        }
        Ok(pieces)
    }

    /// Lists the folder whose entry is at `icb`, its files' paths under `prefix`.
    fn folder(&mut self, icb: (u16, u32), prefix: &str, depth: usize) -> Result<(), UdfError> {
        if depth > MAX_DEPTH || !self.seen.insert(icb) {
            return Ok(());
        }
        let (entry, entry_sector) = self.entry(icb)?;
        if entry.size > MAX_DIRECTORY_BYTES {
            return Err(invalid("folder too large"));
        }
        *self.budget = self
            .budget
            .checked_sub(entry.size.max(SECTOR))
            .ok_or_else(|| invalid("folders too large"))?;
        let pieces = self.pieces(
            if prefix.is_empty() {
                "the root folder"
            } else {
                prefix
            },
            &entry,
            icb.0,
        )?;
        let listing = DiscFile {
            path: prefix.to_string(),
            size: entry.size,
            modified: entry.modified,
            pieces,
            entry_sector,
        };
        let bytes = listing.read(self.image, 0, usize::try_from(entry.size).unwrap_or(0))?;
        for fid in identifiers(&bytes)? {
            if self.listing.files.len() >= MAX_ENTRIES {
                return Err(invalid("too many files"));
            }
            let path = if prefix.is_empty() {
                fid.name.clone()
            } else {
                format!("{prefix}/{}", fid.name)
            };
            if fid.folder {
                if self.listing.folders.len() >= MAX_ENTRIES {
                    return Err(invalid("too many folders"));
                }
                self.listing.folders.push(path.clone());
                self.folder(fid.icb, &path, depth + 1)?;
            } else {
                let (file, entry_sector) = self.entry(fid.icb)?;
                let pieces = self.pieces(&path, &file, fid.icb.0)?;
                self.listing.files.push(DiscFile {
                    path,
                    size: file.size,
                    modified: file.modified,
                    pieces,
                    entry_sector,
                });
            }
        }
        Ok(())
    }
}

/// A file identifier descriptor (ECMA-167 4/14.4), as listed.
struct Identifier {
    name: String,
    folder: bool,
    icb: (u16, u32),
}

/// The file identifiers of a folder's data, but the parent's and those deleted.
fn identifiers(bytes: &[u8]) -> Result<Vec<Identifier>, UdfError> {
    let mut out = Vec::new();
    let mut at = 0_usize;
    while at + 38 <= bytes.len() {
        let fid = bytes.get(at..).unwrap_or_default();
        if u16_at(fid, 0)? != TAG_FILE_IDENTIFIER {
            break;
        }
        verify_tag(fid, 0)?;
        let characteristics = byte_at(fid, 18)?;
        let name_len = usize::from(byte_at(fid, 19)?);
        let icb = long_ad(fid, 20)?;
        let use_len = usize::from(u16_at(fid, 36)?);
        let name_at = 38 + use_len;
        let raw = fid
            .get(name_at..name_at + name_len)
            .ok_or_else(|| invalid("file identifier out of range"))?;
        let deleted = characteristics & 0x04 != 0;
        let parent = characteristics & 0x08 != 0;
        if !deleted && !parent {
            out.push(Identifier {
                name: d_name(raw)?.replace('/', "_"),
                folder: characteristics & 0x02 != 0,
                icb: (icb.reference, icb.block),
            });
        }
        at += (name_at + name_len).div_ceil(4) * 4;
    }
    Ok(out)
}

/// A name in OSTA compressed Unicode (UDF 2.1.1): 8 (a byte a character) or 16 (UTF-16, big-endian).
fn d_name(raw: &[u8]) -> Result<String, UdfError> {
    let (&kind, text) = raw
        .split_first()
        .ok_or_else(|| invalid("empty file identifier"))?;
    match kind {
        8 => Ok(text.iter().map(|byte| char::from(*byte)).collect()),
        16 => {
            let units: Vec<u16> = text
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_be_bytes(*pair))
                .collect();
            Ok(String::from_utf16_lossy(&units))
        }
        other => Err(invalid(format!("file identifier of compression {other}"))),
    }
}

/// Checks a descriptor tag (ECMA-167 3/7.2): its checksum over the tag's bytes but its own, and the CRC of the
/// descriptor's bytes after the tag over the length the tag gives.
fn verify_tag(buf: &[u8], at: usize) -> Result<(), UdfError> {
    let tag = buf
        .get(at..at.saturating_add(16))
        .ok_or_else(|| invalid("short tag"))?;
    let crc_len = usize::from(u16_at(tag, 10)?);
    let body = buf
        .get(at + 16..at + 16 + crc_len)
        .ok_or_else(|| invalid("short tag body"))?;
    if crate::desc::crc_itu(body) != u16_at(tag, 8)? {
        return Err(invalid("bad tag CRC"));
    }
    let sum = tag
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != 4)
        .fold(0_u8, |sum, (_, byte)| sum.wrapping_add(*byte));
    if byte_at(tag, 4)? != sum {
        return Err(invalid("bad tag checksum"));
    }
    Ok(())
}

fn expect_tag(buf: &[u8], tag: u16, what: &str) -> Result<(), UdfError> {
    if u16_at(buf, 0)? == tag {
        Ok(())
    } else {
        Err(invalid(format!("no {what} (tag {tag}) where expected")))
    }
}

fn byte_at(buf: &[u8], at: usize) -> Result<u8, UdfError> {
    buf.get(at)
        .copied()
        .ok_or_else(|| invalid("descriptor out of range"))
}

fn u16_at(buf: &[u8], at: usize) -> Result<u16, UdfError> {
    let bytes = buf
        .get(at..at + 2)
        .and_then(|bytes| <[u8; 2]>::try_from(bytes).ok())
        .ok_or_else(|| invalid("descriptor out of range"))?;
    Ok(u16::from_le_bytes(bytes))
}

fn u32_at(buf: &[u8], at: usize) -> Result<u32, UdfError> {
    let bytes = buf
        .get(at..at + 4)
        .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
        .ok_or_else(|| invalid("descriptor out of range"))?;
    Ok(u32::from_le_bytes(bytes))
}

fn u64_at(buf: &[u8], at: usize) -> Result<u64, UdfError> {
    let bytes = buf
        .get(at..at + 8)
        .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
        .ok_or_else(|| invalid("descriptor out of range"))?;
    Ok(u64::from_le_bytes(bytes))
}

fn invalid(message: impl Into<String>) -> UdfError {
    UdfError::Invalid(message.into())
}

fn io_error(path: &Path, error: &std::io::Error) -> UdfError {
    UdfError::Io {
        path: path.display().to_string(),
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{DiscFile, ImageSource, list_files, list_within};
    use crate::image::{ImageFile, write_dvd_iso};
    use crate::tree::{TreeFile, write_udf250_iso};
    use std::error::Error;
    use std::path::PathBuf;

    /// A folder of the test's own.
    fn folder(name: &str) -> Result<PathBuf, Box<dyn Error>> {
        let dir = std::env::temp_dir().join(format!(
            "disccraft-udf-browse-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// `len` bytes that tell their places apart.
    fn bytes(len: usize, seed: u8) -> Vec<u8> {
        (0..len)
            .map(|index| u8::try_from((index * 7 + usize::from(seed)) % 251).unwrap_or(0))
            .collect()
    }

    fn find<'a>(files: &'a [DiscFile], path: &str) -> Result<&'a DiscFile, Box<dyn Error>> {
        files
            .iter()
            .find(|file| file.path == path)
            .ok_or_else(|| format!("{path} not listed").into())
    }

    /// A Blu-ray image (UDF 2.50, the folders and file entries in the metadata partition, the files' data in the
    /// physical one) reads back file for file, whole and in parts, an empty file too.
    #[test]
    fn a_blu_ray_images_files_read_back() -> Result<(), Box<dyn Error>> {
        let dir = folder("bd")?;
        let contents = [
            ("BDMV/index.bdmv", bytes(120, 1)),
            ("BDMV/MovieObject.bdmv", bytes(4000, 2)),
            ("BDMV/PLAYLIST/00000.mpls", bytes(300, 3)),
            ("BDMV/STREAM/00000.m2ts", bytes(6144 * 9 + 100, 4)),
            ("BDMV/STREAM/00001.m2ts", Vec::new()),
            ("CERTIFICATE/id.bdmv", bytes(104, 5)),
        ];
        let mut files = Vec::new();
        for (index, (path, data)) in contents.iter().enumerate() {
            let source = dir.join(format!("source{index}"));
            std::fs::write(&source, data)?;
            files.push(TreeFile {
                path: (*path).to_string(),
                source,
            });
        }
        let iso = dir.join("disc.iso");
        write_udf250_iso(&files, "DISC", &iso, 0)?;
        let image = ImageSource::open(&[iso])?;
        let listed = list_files(&image)?;
        assert_eq!(listed.len(), contents.len());
        for (path, data) in &contents {
            let file = find(&listed, path)?;
            assert_eq!(file.size, u64::try_from(data.len())?, "{path}");
            assert_eq!(&file.read_all(&image, 1 << 20)?, data, "{path}");
        }
        let stream = find(&listed, "BDMV/STREAM/00000.m2ts")?;
        let (_, data) = &contents[3];
        assert_eq!(stream.read(&image, 6000, 500)?, data[6000..6500].to_vec());
        // Past the end: what there is.
        assert_eq!(
            stream
                .read(&image, u64::try_from(data.len())? - 10, 500)?
                .len(),
            10
        );
        assert!(stream.read_all(&image, 100).is_err(), "over the limit");
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    /// A Blu-ray image of `contents` written in `dir`, as bytes.
    fn blu_ray_image(
        dir: &std::path::Path,
        contents: &[(&str, Vec<u8>)],
    ) -> Result<Vec<u8>, Box<dyn Error>> {
        let mut files = Vec::new();
        for (index, (path, data)) in contents.iter().enumerate() {
            let source = dir.join(format!("source{index}"));
            std::fs::write(&source, data)?;
            files.push(TreeFile {
                path: (*path).to_string(),
                source,
            });
        }
        let iso = dir.join("disc.iso");
        write_udf250_iso(&files, "DISC", &iso, 0)?;
        Ok(std::fs::read(&iso)?)
    }

    /// The sectors of `image` with the descriptor tag `tag` (and, for a file entry, the file type `file_type`).
    fn tagged(image: &[u8], tag: u16, file_type: Option<u8>) -> Vec<usize> {
        image
            .as_chunks::<2048>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, sector)| {
                u16::from_le_bytes([sector[0], sector[1]]) == tag
                    && file_type.is_none_or(|kind| sector[27] == kind)
            })
            .map(|(n, _)| n)
            .collect()
    }

    /// `image` with the sectors `sectors` zeroed, written as `name` in `dir`.
    fn damaged(
        dir: &std::path::Path,
        image: &[u8],
        sectors: &[usize],
        name: &str,
    ) -> Result<ImageSource, Box<dyn Error>> {
        let mut image = image.to_vec();
        for n in sectors {
            image[n * 2048..(n + 1) * 2048].fill(0);
        }
        let path = dir.join(name);
        std::fs::write(&path, &image)?;
        Ok(ImageSource::open(&[path])?)
    }

    /// M6.706: when the metadata partition's main copy is damaged (its file set descriptor, or the metadata file's
    /// entry), the files are listed from its mirror (UDF 2.50 2.2.13); before, the image did not list. With both
    /// copies damaged it is still an error, the main copy's.
    #[test]
    fn a_blu_ray_image_lists_from_the_metadata_mirror() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("udf-browse-mirror")?;
        let contents = [
            ("BDMV/index.bdmv", bytes(120, 1)),
            ("BDMV/STREAM/00000.m2ts", bytes(5000, 2)),
        ];
        let whole = blu_ray_image(dir.path(), &contents)?;
        let file_sets = tagged(&whole, 256, None);
        let metadata_file = tagged(&whole, 266, Some(250));
        assert_eq!((file_sets.len(), metadata_file.len()), (2, 1));
        for (sectors, name) in [
            (&file_sets[..1], "fsd.iso"),
            (&metadata_file[..], "file.iso"),
        ] {
            let image = damaged(dir.path(), &whole, sectors, name)?;
            let listed = list_files(&image)?;
            assert_eq!(listed.len(), contents.len(), "{name}");
            for (path, data) in &contents {
                assert_eq!(
                    &find(&listed, path)?.read_all(&image, 1 << 20)?,
                    data,
                    "{name}"
                );
            }
        }
        let error = list_files(&damaged(dir.path(), &whole, &file_sets, "both.iso")?)
            .err()
            .ok_or("listed with both copies damaged")?;
        assert!(error.to_string().contains("file set descriptor"), "{error}");
        Ok(())
    }

    /// M6.706: a listing reads at most its budget of folders' identifiers (a folder counting at least a sector), the
    /// main copy's and the mirror's together.
    #[test]
    fn a_listing_reads_its_folders_within_a_budget() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("udf-browse-budget")?;
        let contents = [
            ("BDMV/index.bdmv", bytes(120, 1)),
            ("BDMV/STREAM/00000.m2ts", bytes(5000, 2)),
        ];
        let whole = blu_ray_image(dir.path(), &contents)?;
        let image = damaged(dir.path(), &whole, &[], "whole.iso")?;
        // Three folders: the root, BDMV and STREAM.
        assert!(list_within(&image, 3 * 2048).is_ok());
        assert!(list_within(&image, 3 * 2048 - 1).is_err());
        // The main copy's files' entries damaged: its listing reads at least the root and BDMV before it fails, and
        // the mirror's then has too little left.
        let main_files: Vec<usize> = tagged(&whole, 266, Some(5)).into_iter().take(2).collect();
        let image = damaged(dir.path(), &whole, &main_files, "files.iso")?;
        assert!(list_within(&image, 3 * 2048).is_err());
        assert_eq!(list_within(&image, 6 * 2048)?.files.len(), contents.len());
        Ok(())
    }

    /// A DVD image (UDF 1.02 bridge) reads back too, and an image in two parts (a DDP image of two layers) reads as
    /// the one it was cut from.
    #[test]
    fn a_dvd_images_files_read_back_from_one_part_or_two() -> Result<(), Box<dyn Error>> {
        let dir = folder("dvd")?;
        let contents = [
            ("VIDEO_TS.IFO", bytes(2048 * 3, 6)),
            ("VIDEO_TS.VOB", bytes(2048 * 40, 7)),
            ("VTS_01_0.IFO", bytes(2048 * 2, 8)),
            ("VTS_01_1.VOB", bytes(2048 * 300, 9)),
        ];
        let mut files = Vec::new();
        for (name, data) in &contents {
            let source = dir.join(name);
            std::fs::write(&source, data)?;
            files.push(ImageFile {
                name: (*name).to_string(),
                source,
            });
        }
        let iso = dir.join("disc.iso");
        write_dvd_iso(&files, "DISC", &iso, 0)?;
        let check = |image: &ImageSource| -> Result<(), Box<dyn Error>> {
            let listed = list_files(image)?;
            for (name, data) in &contents {
                let file = find(&listed, &format!("VIDEO_TS/{name}"))?;
                assert_eq!(&file.read_all(image, 1 << 20)?, data, "{name}");
            }
            Ok(())
        };
        check(&ImageSource::open(std::slice::from_ref(&iso))?)?;
        // Cut in the middle of a file's data.
        let whole = std::fs::read(&iso)?;
        let cut = whole.len() - 2048 * 100 - 1000;
        let (first, second) = (dir.join("layer0.dat"), dir.join("layer1.dat"));
        std::fs::write(&first, &whole[..cut])?;
        std::fs::write(&second, &whole[cut..])?;
        // The first part alone is an image cut short, which says so and names the file (M6.904).
        let error = list_files(&ImageSource::open(std::slice::from_ref(&first))?)
            .err()
            .map_or_else(String::new, |error| error.to_string());
        assert!(
            error.contains("cut short") && error.contains("VIDEO_TS/VTS_01_1.VOB goes on to byte"),
            "{error}"
        );
        let parts = ImageSource::open(&[first, second])?;
        assert_eq!(parts.len(), u64::try_from(whole.len())?);
        check(&parts)?;
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    /// What is not a UDF image is an error, not a crash.
    #[test]
    fn other_files_are_errors() -> Result<(), Box<dyn Error>> {
        let dir = folder("other")?;
        let short = dir.join("short.iso");
        std::fs::write(&short, bytes(1000, 1))?;
        assert!(list_files(&ImageSource::open(&[short])?).is_err());
        let noise = dir.join("noise.iso");
        std::fs::write(&noise, bytes(2048 * 400, 2))?;
        assert!(list_files(&ImageSource::open(&[noise])?).is_err());
        assert!(ImageSource::open(&[dir.join("missing.iso")]).is_err());
        assert!(ImageSource::open(&[]).is_err());
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
