//! A file's access units read without reading far past each (M6.1013).
//!
//! craft-media reads a megabyte of a program stream from where a unit starts, however small the unit is: to take the
//! pictures and the sound out of 2.4 GB of files, 120 GB were read. The file it is given here ends a little after the
//! unit. A unit that is not whole in that is read from the whole file, as before.

use std::cell::Cell;
use std::io;

use craft_media::mpegts::{File, Result};
use craft_media::source::ByteSource;

/// How far after the units of a stream those of the others may go on before the next unit is there, beside as much again
/// as the units themselves take.
const BETWEEN_UNITS: u64 = 128 * 1024;

/// A file up to a place in it, noting where it is read first.
struct UpTo<'a, S: ?Sized> {
    /// `None`: nothing can be read, only noted.
    source: Option<&'a S>,
    end: u64,
    first: Cell<Option<u64>>,
}

impl<S: ByteSource + ?Sized> ByteSource for UpTo<'_, S> {
    fn len(&self) -> u64 {
        self.end
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        if self.first.get().is_none() {
            self.first.set(Some(offset));
        }
        let after = u64::try_from(buf.len())
            .ok()
            .and_then(|length| offset.checked_add(length));
        match self.source {
            Some(source) if after.is_some_and(|after| after <= self.end) => {
                source.read_at(offset, buf)
            }
            _ => Err(io::ErrorKind::UnexpectedEof.into()),
        }
    }
}

/// The units of stream `stream` of a file, quickest one after another.
pub struct NearUnits<'a, S: ?Sized> {
    source: &'a S,
    file: &'a File,
    stream: usize,
    /// The unit read last, and where in the file reading it began.
    last: Option<(usize, u64)>,
}

impl<'a, S: ByteSource + ?Sized> NearUnits<'a, S> {
    /// The units of stream `stream` of `file`, whose bytes are `source`.
    pub const fn new(source: &'a S, file: &'a File, stream: usize) -> Self {
        Self {
            source,
            file,
            stream,
            last: None,
        }
    }

    /// Unit `unit`, as [`File::read_unit`] gives it.
    ///
    /// # Errors
    ///
    /// Those of [`File::read_unit`].
    pub fn read(&mut self, unit: usize) -> Result<Vec<u8>> {
        if let Some(bytes) = self.read_near(unit) {
            return Ok(bytes);
        }
        self.last = None;
        self.file.read_unit(self.source, self.stream, unit)
    }

    /// The unit from about where it is; `None` when it is not whole there.
    fn read_near(&mut self, unit: usize) -> Option<Vec<u8>> {
        let size = self.file.streams.get(self.stream)?.units.get(unit)?.size;
        let length = self.source.len();
        if self.last.is_none_or(|(last, _)| last > unit) {
            // Where it is: where reading it would begin.
            let nothing = UpTo::<S> {
                source: None,
                end: length,
                first: Cell::new(None),
            };
            let _ = self.file.read_unit(&nothing, self.stream, unit);
            self.last = Some((unit, nothing.first.get()?));
        }
        let end = self.end_of(unit)?;
        if end >= length {
            return None;
        }
        let near = UpTo {
            source: Some(self.source),
            end,
            first: Cell::new(None),
        };
        let bytes = self.file.read_unit(&near, self.stream, unit).ok()?;
        self.last = Some((unit, near.first.get()?));
        (u32::try_from(bytes.len()) == Ok(size)).then_some(bytes)
    }

    /// Where in the file unit `unit` has ended in an ordinary file, told from the place of one at or before it.
    fn end_of(&self, unit: usize) -> Option<u64> {
        let (last, at) = self.last?;
        let units = &self.file.streams.get(self.stream)?.units;
        let sizes = units.get(last..=unit)?;
        let bytes: u64 = sizes.iter().map(|unit| u64::from(unit.size)).sum();
        at.checked_add(bytes.checked_mul(2)?)?
            .checked_add(BETWEEN_UNITS)
    }
}

/// Unit `unit` of stream `stream` of `file`, whose bytes are `source`, as [`File::read_unit`] gives it
/// ([`NearUnits`], for one of them).
///
/// # Errors
///
/// Those of [`File::read_unit`].
pub fn read_unit<S: ByteSource + ?Sized>(
    source: &S,
    file: &File,
    stream: usize,
    unit: usize,
) -> Result<Vec<u8>> {
    NearUnits::new(source, file, stream).read(unit)
}
