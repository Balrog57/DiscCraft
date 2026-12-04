//! `CERTIFICATE/id.bdmv` of an unprotected disc (M6.626).
//!
//! Encore CS6 writes this 104-byte file (and the same bytes in `CERTIFICATE/BACKUP/id.bdmv`) on every Blu-ray it
//! builds: the type indicator `BDID`, the version `0200`, 32 bytes of 0, 20 bytes of `FF` (the place of the disc's
//! organization and disc IDs, all ones: none given), and 44 bytes of 0. Read from its output as a black box (the
//! English Encore of a tester and the Japanese one here wrote the same bytes); see docs/formats/bdmv.md.

use crate::VERSION;

/// The bytes before the IDs: type indicator, version and 32 bytes of 0.
const ID_START: usize = 40;
/// The IDs' bytes (all `FF`: no organization or disc ID).
const ID_BYTES: usize = 20;
/// The file's size.
pub const ID_FILE_BYTES: usize = 104;

/// `id.bdmv` as Encore writes it for an unprotected disc.
#[must_use]
pub fn write_id() -> Vec<u8> {
    let mut bytes = Vec::with_capacity(ID_FILE_BYTES);
    bytes.extend_from_slice(b"BDID");
    bytes.extend_from_slice(VERSION);
    bytes.resize(ID_START, 0);
    bytes.resize(ID_START + ID_BYTES, 0xFF);
    bytes.resize(ID_FILE_BYTES, 0);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_bdmv_is_the_bytes_encore_writes() {
        let bytes = write_id();
        assert_eq!(bytes.len(), 104);
        assert_eq!(bytes.get(..8), Some(b"BDID0200".as_slice()));
        assert!(
            bytes
                .get(8..40)
                .is_some_and(|zeros| zeros.iter().all(|byte| *byte == 0))
        );
        assert!(
            bytes
                .get(40..60)
                .is_some_and(|ids| ids.iter().all(|byte| *byte == 0xFF))
        );
        assert!(
            bytes
                .get(60..)
                .is_some_and(|zeros| zeros.iter().all(|byte| *byte == 0))
        );
    }
}
