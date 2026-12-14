//! Sector sinks for DVD VOBS output.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// DVD sector size in bytes.
pub const SECTOR: usize = 2048;

/// Maximum sectors kept in one VOB file, keeping each file below 1 GiB.
pub const VOB_FILE_MAX_SECTORS: u32 = 524_287;

/// Output sink that receives complete DVD sectors.
pub trait SectorSink {
    /// Append one sector.
    fn write_sector(&mut self, sector: &[u8; SECTOR]) -> io::Result<()>;

    /// Overwrite one sector by index from the first sector ever written.
    fn overwrite_sector(&mut self, index: u32, sector: &[u8; SECTOR]) -> io::Result<()>;

    /// Take the last `count` sectors back, as if they had not been appended.
    fn take_back(&mut self, count: u32) -> io::Result<()>;

    /// Flush buffered output.
    fn finish(&mut self) -> io::Result<()>;
}

/// In-memory sector sink, mainly for tests.
#[derive(Debug, Default)]
pub struct MemorySink {
    /// Written sectors.
    pub sectors: Vec<[u8; SECTOR]>,
}

impl SectorSink for MemorySink {
    fn write_sector(&mut self, sector: &[u8; SECTOR]) -> io::Result<()> {
        self.sectors.push(*sector);
        Ok(())
    }

    fn overwrite_sector(&mut self, index: u32, sector: &[u8; SECTOR]) -> io::Result<()> {
        let slot = self
            .sectors
            .get_mut(usize::try_from(index).map_err(|_| invalid_input("sector index"))?);
        match slot {
            Some(slot) => {
                *slot = *sector;
                Ok(())
            }
            None => Err(invalid_input("sector index out of range")),
        }
    }

    fn take_back(&mut self, count: u32) -> io::Result<()> {
        let left = usize::try_from(count)
            .ok()
            .and_then(|count| self.sectors.len().checked_sub(count))
            .ok_or_else(|| invalid_input("more sectors than there are"))?;
        self.sectors.truncate(left);
        Ok(())
    }

    fn finish(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// How much of a VOB file is written at once (M6.1010: it was 8 KiB, a million writes for a full DVD-9).
const WRITTEN_AT_ONCE: usize = 1 << 20;

/// File sink that writes `VTS_xx_n.VOB` files.
#[derive(Debug)]
pub struct VobFileSink {
    dir: PathBuf,
    vts: u8,
    current: Option<BufWriter<File>>,
    current_file: u32,
    /// The file a sector was last written over in, and its number: the navigation packs, one after another, are
    /// (M6.1010: the file was opened for each of them, some 14,000 times for a film of two hours).
    overwritten: Option<(u32, File)>,
    /// How many times a file was opened to write over a sector.
    #[cfg(test)]
    opened: u32,
    sectors_written: u32,
    /// Maximum sectors per VOB file. Tests may lower this value.
    pub max_sectors: u32,
    created: Vec<u32>,
}

impl VobFileSink {
    /// Create a sink for title set `vts` in `dir`.
    pub fn new(dir: &Path, vts: u8) -> Self {
        Self {
            dir: dir.to_path_buf(),
            vts,
            current: None,
            current_file: 0,
            overwritten: None,
            #[cfg(test)]
            opened: 0,
            sectors_written: 0,
            max_sectors: VOB_FILE_MAX_SECTORS,
            created: Vec::new(),
        }
    }

    /// Return paths of VOB files created so far, in file-number order.
    pub fn files(&self) -> Vec<PathBuf> {
        self.created.iter().map(|&n| self.path(n)).collect()
    }

    fn path(&self, file_no: u32) -> PathBuf {
        self.dir
            .join(format!("VTS_{:02}_{}.VOB", self.vts, file_no))
    }

    fn file_no_for_sector(&self, index: u32) -> io::Result<u32> {
        if self.max_sectors == 0 {
            return Err(invalid_input("max_sectors must be non-zero"));
        }
        let file_no = index
            .checked_div(self.max_sectors)
            .and_then(|v| v.checked_add(1))
            .ok_or_else(|| invalid_input("sector index overflow"))?;
        if file_no > 9 {
            return Err(invalid_input("too many VOB files"));
        }
        Ok(file_no)
    }

    fn mark_created(&mut self, file_no: u32) {
        if !self.created.contains(&file_no) {
            self.created.push(file_no);
            self.created.sort_unstable();
        }
    }

    fn open_writer(&mut self, file_no: u32) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(self.path(file_no))?;
        self.current = Some(BufWriter::with_capacity(WRITTEN_AT_ONCE, file));
        self.current_file = file_no;
        self.mark_created(file_no);
        Ok(())
    }

    fn rotate_to(&mut self, desired: u32) -> io::Result<()> {
        if let Some(writer) = self.current.as_mut() {
            writer.flush()?;
        }
        self.current = None;
        self.open_writer(desired)
    }
}

impl SectorSink for VobFileSink {
    fn write_sector(&mut self, sector: &[u8; SECTOR]) -> io::Result<()> {
        let desired = self.file_no_for_sector(self.sectors_written)?;
        if self.current.is_none() || self.current_file != desired {
            self.rotate_to(desired)?;
        }
        if let Some(writer) = self.current.as_mut() {
            writer.write_all(sector)?;
        } else {
            return Err(invalid_input("missing VOB writer"));
        }
        self.sectors_written = self
            .sectors_written
            .checked_add(1)
            .ok_or_else(|| invalid_input("sector count overflow"))?;
        Ok(())
    }

    fn overwrite_sector(&mut self, index: u32, sector: &[u8; SECTOR]) -> io::Result<()> {
        if let Some(writer) = self.current.as_mut() {
            writer.flush()?;
        }
        let file_no = self.file_no_for_sector(index)?;
        let offset = u64::from(index % self.max_sectors)
            .checked_mul(u64::try_from(SECTOR).map_err(|_| invalid_input("sector size"))?)
            .ok_or_else(|| invalid_input("sector offset overflow"))?;
        let (_, mut file) = match self.overwritten.take() {
            Some(open) if open.0 == file_no => open,
            _ => {
                fs::create_dir_all(&self.dir)?;
                let path = self.path(file_no);
                self.mark_created(file_no);
                #[cfg(test)]
                {
                    self.opened += 1;
                }
                let file = OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(path)?;
                (file_no, file)
            }
        };
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(sector)?;
        self.overwritten = Some((file_no, file));
        Ok(())
    }

    fn take_back(&mut self, count: u32) -> io::Result<()> {
        self.finish()?;
        self.sectors_written = self
            .sectors_written
            .checked_sub(count)
            .ok_or_else(|| invalid_input("more sectors than there are"))?;
        let file_no = self.file_no_for_sector(self.sectors_written)?;
        let inside = u64::from(self.sectors_written % self.max_sectors);
        // The files none of whose sectors stay.
        let gone = |created: u32| created > file_no || (created == file_no && inside == 0);
        for created in self.created.iter().filter(|created| gone(**created)) {
            fs::remove_file(self.path(*created))?;
        }
        self.created.retain(|created| !gone(*created));
        if inside > 0 {
            let mut file = OpenOptions::new().write(true).open(self.path(file_no))?;
            let bytes = inside.saturating_mul(SECTOR as u64);
            file.set_len(bytes)?;
            file.seek(SeekFrom::Start(bytes))?;
            self.current = Some(BufWriter::with_capacity(WRITTEN_AT_ONCE, file));
            self.current_file = file_no;
        }
        Ok(())
    }

    fn finish(&mut self) -> io::Result<()> {
        if let Some(writer) = self.current.as_mut() {
            writer.flush()?;
        }
        self.current = None;
        self.overwritten = None;
        Ok(())
    }
}

fn invalid_input(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{MemorySink, SECTOR, SectorSink, VobFileSink};

    /// M6.1010: the sectors written over, file after file and back again, are what they are in memory, and each file is
    /// opened once for those next to each other.
    #[test]
    fn a_file_is_opened_once_for_the_sectors_written_over() {
        let dir = disccraft_test_support::TempDir::new("sink-over").unwrap();
        let mut files = VobFileSink::new(dir.path(), 1);
        files.max_sectors = 4;
        let mut memory = MemorySink::default();
        for sink in [&mut files as &mut dyn SectorSink, &mut memory] {
            for number in 0..10 {
                sink.write_sector(&[number; SECTOR]).unwrap();
            }
            // While the last file is still being written, too.
            sink.overwrite_sector(9, &[50; SECTOR]).unwrap();
            sink.write_sector(&[10; SECTOR]).unwrap();
            sink.finish().unwrap();
            for number in [0, 2, 3, 4, 5, 8, 1] {
                sink.overwrite_sector(number, &[100 + number as u8; SECTOR])
                    .unwrap();
            }
            sink.finish().unwrap();
        }
        let written: Vec<u8> = files
            .files()
            .iter()
            .flat_map(|file| std::fs::read(file).unwrap())
            .step_by(SECTOR)
            .collect();
        let kept: Vec<u8> = memory.sectors.iter().map(|sector| sector[0]).collect();
        assert_eq!(written, kept);
        assert_eq!(written, [100, 101, 102, 103, 104, 105, 6, 7, 108, 50, 10]);
        // Files 3 (as it was written), 1, 2, 3 and 1.
        assert_eq!(files.opened, 5);
    }

    /// M6.919: sectors taken back, also over the end of a file, are written anew.
    #[test]
    fn sectors_are_taken_back() {
        let dir = disccraft_test_support::TempDir::new("sink").unwrap();
        for back in [0_u8, 1, 3, 4, 5, 8, 9] {
            let mut files = VobFileSink::new(dir.path(), 1);
            files.max_sectors = 4;
            let mut memory = MemorySink::default();
            for sink in [&mut files as &mut dyn SectorSink, &mut memory] {
                for number in 0..9 {
                    sink.write_sector(&[number; SECTOR]).unwrap();
                }
                sink.take_back(u32::from(back)).unwrap();
                for number in 0..back / 2 {
                    sink.write_sector(&[100 + number; SECTOR]).unwrap();
                }
                sink.finish().unwrap();
                assert!(sink.take_back(100).is_err());
            }
            let written: Vec<u8> = files
                .files()
                .iter()
                .flat_map(|file| std::fs::read(file).unwrap())
                .step_by(SECTOR)
                .collect();
            let expected: Vec<u8> = (0..9 - back)
                .chain((0..back / 2).map(|n| 100 + n))
                .collect();
            assert_eq!(written, expected);
            let kept: Vec<u8> = memory.sectors.iter().map(|sector| sector[0]).collect();
            assert_eq!(kept, expected);
        }
    }
}
