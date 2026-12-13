//! Where the picture of an AVI or an Ogg file ends (M6.859). The media reader takes such a file to be as long as the
//! longest of its streams, so a file whose sound runs on after its picture made a clip that much longer, its last
//! picture held: what M6.666 is for Matroska files. Every other container's file is as long as its picture, and so is an
//! AVI of DV or MPEG video, which DiscCraft reads itself.

use std::path::Path;
use std::sync::Arc;

use filmcraft_media::SharedReader;
use filmcraft_media::reader::{FileReader, read_range};
use filmcraft_time::{FrameRate, Tick};

/// Where the picture of the AVI or Ogg file `path` ends, shown at `rate` (as the media reader shows them, one a frame
/// from the file's start); `None` for a file of another kind, and for one that does not tell how many pictures it has.
pub(crate) fn of(path: &Path, rate: FrameRate) -> Option<Tick> {
    const FACT: &str = "pictures";
    if !is_avi_or_ogg(path) {
        return None;
    }
    let known = crate::media_cache::fact(FACT, path).and_then(|known| known.parse::<u64>().ok());
    let pictures = known.unwrap_or_else(|| {
        let pictures = counted(path).unwrap_or(0);
        crate::media_cache::remember(FACT, path, &pictures.to_string());
        pictures
    });
    let pictures = i64::try_from(pictures).ok().filter(|count| *count > 0)?;
    Some(rate.tick_of(pictures)).filter(|end| end.0 > 0)
}

/// Whether the file `path` starts as an AVI or an Ogg file does.
pub(crate) fn is_avi_or_ogg(path: &Path) -> bool {
    let mut head = [0_u8; 12];
    let read = std::fs::File::open(path)
        .ok()
        .and_then(|mut file| crate::mkv_probe::read_at(&mut file, 0, &mut head));
    read == Some(head.len())
        && (head.starts_with(b"OggS") || (head.starts_with(b"RIFF") && head.ends_with(b"AVI ")))
}

/// How many pictures the AVI or Ogg file `path` has.
fn counted(path: &Path) -> Option<u64> {
    let reader: SharedReader = Arc::new(FileReader::open(path).ok()?);
    if read_range(&*reader, 0, 4).ok()? == b"OggS" {
        return crate::own_source::theora_pictures(&reader);
    }
    let avi = crate::avi::read_avi(&reader)?;
    let number = avi
        .streams
        .iter()
        .position(|stream| &stream.kind == b"vids")?;
    avi.pictures(&reader, number)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut bytes = id.to_vec();
        bytes.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
        bytes.extend_from_slice(body);
        bytes.resize(bytes.len().next_multiple_of(2), 0);
        bytes
    }

    fn list(kind: &[u8; 4], parts: &[Vec<u8>]) -> Vec<u8> {
        chunk(b"LIST", &[kind.to_vec(), parts.concat()].concat())
    }

    /// An AVI whose video stream says it is `length` frames long, with `more` in its stream list, `index` after its
    /// `movi` list and `parts` more RIFF parts.
    fn avi(length: u32, more: &[u8], index: &[u8], parts: usize) -> Vec<u8> {
        let mut header = [0u8; 56];
        header[..8].copy_from_slice(b"vidsMJPG");
        header[20..24].copy_from_slice(&1001u32.to_le_bytes());
        header[24..28].copy_from_slice(&30_000u32.to_le_bytes());
        header[32..36].copy_from_slice(&length.to_le_bytes());
        let stream = list(b"strl", &[chunk(b"strh", &header), more.to_vec()]);
        let movie = list(b"movi", &[chunk(b"00dc", &[0; 4])]);
        let hdrl = list(b"hdrl", &[chunk(b"avih", &[0; 56]), stream]);
        let body = [b"AVI ".to_vec(), hdrl, movie.clone(), index.to_vec()].concat();
        let mut file = chunk(b"RIFF", &body);
        for _ in 0..parts {
            let part = [b"AVIX".to_vec(), movie.clone()].concat();
            file.extend_from_slice(&chunk(b"RIFF", &part));
        }
        file
    }

    /// An `idx1` of these chunks.
    fn index(chunks: &[&[u8; 4]]) -> Vec<u8> {
        let entries: Vec<u8> = chunks
            .iter()
            .flat_map(|id| [id.as_slice(), &[0; 12]].concat())
            .collect();
        chunk(b"idx1", &entries)
    }

    /// An index of indexes that says it has `used` of indexes of so many frames.
    fn indexes(used: u32, frames: &[u32]) -> Vec<u8> {
        let mut body = vec![4, 0, 0, 0];
        body.extend_from_slice(&used.to_le_bytes());
        body.resize(24, 0);
        for count in frames {
            body.extend_from_slice(&[0; 12]);
            body.extend_from_slice(&count.to_le_bytes());
        }
        chunk(b"indx", &body)
    }

    /// The pictures of an AVI are those its indexes list, or those its header says when that is more; a file with no
    /// index is left as long as the media reader gives it.
    #[test]
    fn an_avi_s_pictures_are_counted_from_its_indexes() {
        let dir = disccraft_test_support::TempDir::new("picture-end").unwrap();
        let path = dir.join("a.avi");
        let pictures = |file: Vec<u8>| {
            std::fs::write(&path, file).unwrap();
            counted(&path)
        };
        let three = index(&[b"00dc", b"01wb", b"00pc", b"00dc", b"01wb", b"00db"]);
        assert_eq!(pictures(avi(2, &[], &three, 0)), Some(3));
        assert_eq!(pictures(avi(7, &[], &three, 0)), Some(7));
        assert_eq!(pictures(avi(7, &[], &[], 0)), None);
        // Of a file of several parts `idx1` lists the first one's alone.
        assert_eq!(pictures(avi(2, &[], &three, 2)), None);
        let all = indexes(2, &[900, 100, 5_000]);
        assert_eq!(pictures(avi(900, &all, &three, 2)), Some(1_000));
        // An index that says it holds more than it does.
        assert_eq!(
            pictures(avi(2, &indexes(u32::MAX, &[10]), &[], 0)),
            Some(10)
        );
        assert_eq!(pictures(b"RIFF\xff\xff\xff\xffAVI ".to_vec()), None);
    }
}
