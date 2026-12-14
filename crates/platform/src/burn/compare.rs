//! Reading a written disc back and comparing it with its image (M9.38).

use super::{BurnError, SECTOR_BYTES};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};

/// The bytes read at a time when a disc is verified (512 sectors).
const VERIFY_CHUNK: usize = 1 << 20;
/// What the verify buffers are aligned to (unbuffered reads need the sector size or more).
pub(super) const VERIFY_ALIGN: usize = 4096;

/// A buffer of `len` bytes starting at a multiple of [`VERIFY_ALIGN`] in memory, inside `storage`.
pub(super) fn aligned(storage: &mut Vec<u8>, len: usize) -> &mut [u8] {
    storage.clear();
    storage.resize(len.saturating_add(VERIFY_ALIGN), 0);
    let offset = storage
        .as_ptr()
        .align_offset(VERIFY_ALIGN)
        .min(VERIFY_ALIGN);
    let end = offset.saturating_add(len).min(storage.len());
    storage.get_mut(offset..end).unwrap_or_default()
}

/// Reads `buffer` full from `from`, or as much as there is: the bytes read.
pub(super) fn read_full(from: &mut impl Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut done = 0;
    while let Some(rest) = buffer.get_mut(done..).filter(|rest| !rest.is_empty()) {
        match from.read(rest) {
            Ok(0) => break,
            Ok(read) => done += read,
            Err(failure) if failure.kind() == std::io::ErrorKind::Interrupted => {}
            Err(failure) => return Err(failure),
        }
    }
    Ok(done)
}

/// Compares the first `size` bytes (a whole number of sectors) of `disc` with `image`, [`VERIFY_CHUNK`] at a time
/// into buffers aligned for unbuffered reads, telling `progress` how far (0 to 1).
///
/// # Errors
///
/// [`BurnError::VerifyMismatch`] at the first sector that differs; [`BurnError::VerifyRead`] when the disc cannot be
/// read or ends first; [`BurnError::Image`] when the image cannot be read; [`BurnError::Cancelled`] when `cancel` is set.
pub(super) fn compare_with_image(
    image: &mut impl Read,
    disc: &mut impl Read,
    size: u64,
    progress: &dyn Fn(f32),
    cancel: &AtomicBool,
) -> Result<(), BurnError> {
    let (mut image_storage, mut disc_storage) = (Vec::new(), Vec::new());
    let sector_bytes = usize::try_from(SECTOR_BYTES).unwrap_or(2048);
    let mut done = 0u64;
    progress(0.0);
    while done < size {
        if cancel.load(Ordering::Relaxed) {
            return Err(BurnError::Cancelled);
        }
        let want = usize::try_from((size - done).min(VERIFY_CHUNK as u64)).unwrap_or(VERIFY_CHUNK);
        let expected = aligned(&mut image_storage, want);
        let from_image =
            read_full(image, expected).map_err(|failure| BurnError::Image(failure.to_string()))?;
        if from_image < want {
            return Err(BurnError::Image(format!(
                "it ends at byte {}, before {size}",
                done + from_image as u64
            )));
        }
        let found = aligned(&mut disc_storage, want);
        let from_disc = read_full(disc, found).map_err(|failure| {
            BurnError::VerifyRead(format!("sector {}: {failure}", done / SECTOR_BYTES))
        })?;
        let compared = from_disc.min(want);
        let (expected, found) = (
            expected.get(..compared).unwrap_or_default(),
            found.get(..compared).unwrap_or_default(),
        );
        if let Some(at) = expected
            .chunks(sector_bytes)
            .zip(found.chunks(sector_bytes))
            .position(|(a, b)| a != b)
        {
            return Err(BurnError::VerifyMismatch {
                sector: done / SECTOR_BYTES + at as u64,
            });
        }
        if from_disc < want {
            return Err(BurnError::VerifyRead(format!(
                "the disc ends at sector {}, the image at sector {}",
                (done + from_disc as u64) / SECTOR_BYTES,
                size / SECTOR_BYTES
            )));
        }
        done += want as u64;
        // `as` is exact enough for a fraction.
        progress((done as f64 / size as f64) as f32);
    }
    Ok(())
}
