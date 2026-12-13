//! Whether a navigation file is all there (M6.904): its type indicator, and every block its header gives the place of
//! inside the file. Read from the header alone, so another tool's file with more in it than DiscCraft reads counts as
//! whole too.

/// A navigation file of `BDMV`, by its type indicator and the places its header gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavFile {
    /// `index.bdmv`.
    Index,
    /// `MovieObject.bdmv`.
    MovieObject,
    /// `PLAYLIST/*.mpls`.
    PlayList,
    /// `CLIPINF/*.clpi`.
    ClipInfo,
}

impl NavFile {
    /// The type indicator at the file's start.
    fn indicator(self) -> &'static [u8; 4] {
        match self {
            NavFile::Index => b"INDX",
            NavFile::MovieObject => b"MOBJ",
            NavFile::PlayList => b"MPLS",
            NavFile::ClipInfo => b"HDMV",
        }
    }

    /// Where the header gives the blocks' start addresses (bytes from the file's start).
    fn addresses(self) -> &'static [usize] {
        match self {
            // Indexes, ExtensionData.
            NavFile::Index => &[8, 12],
            // ExtensionData.
            NavFile::MovieObject => &[8],
            // PlayList, PlayListMark, ExtensionData.
            NavFile::PlayList => &[8, 12, 16],
            // SequenceInfo, ProgramInfo, CPI, ClipMark, ExtensionData.
            NavFile::ClipInfo => &[8, 12, 16, 20, 24],
        }
    }

    /// Whether `data` is a file of this kind with all its blocks: the one after the header (which is 40 bytes long,
    /// then the block's length) and those the header gives the start of (0 for one that is not there).
    #[must_use]
    pub fn is_whole(self, data: &[u8]) -> bool {
        let word = |at: usize| -> Option<u64> {
            let bytes = data.get(at..at.checked_add(4)?)?;
            Some(u64::from(u32::from_be_bytes(bytes.try_into().ok()?)))
        };
        let inside = |start: u64| {
            usize::try_from(start)
                .ok()
                .and_then(word)
                .is_some_and(|length| start + 4 + length <= data.len() as u64)
        };
        data.starts_with(self.indicator())
            && inside(40)
            && self
                .addresses()
                .iter()
                .all(|at| word(*at).is_some_and(|start| start == 0 || inside(start)))
    }
}

/// The source packets (192 bytes each) a clip information file says its stream file has: number_of_source_packets in
/// its ClipInfo block (length (4), reserved (2), Clip_stream_type (1), application_type (1), flags (4),
/// TS_recording_rate (4), number_of_source_packets (4)).
#[must_use]
pub fn clip_source_packets(data: &[u8]) -> Option<u32> {
    if !data.starts_with(NavFile::ClipInfo.indicator()) {
        return None;
    }
    let bytes = data.get(56..60)?;
    Some(u32::from_be_bytes(bytes.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::{NavFile, clip_source_packets};
    use crate::clpi::{ClipInfo, write_clpi};
    use crate::index::{IndexTable, write_index};
    use crate::mobj::{MovieObject, NavCommand, write_movie_objects};
    use crate::mpls::{PlayItem, PlayList, write_mpls};

    #[test]
    fn a_file_cut_anywhere_is_not_whole() {
        let clip = write_clpi(&ClipInfo {
            source_packets: 4321,
            ..ClipInfo::default()
        })
        .unwrap();
        assert_eq!(clip_source_packets(&clip), Some(4321));
        let files = [
            (
                NavFile::Index,
                write_index(&IndexTable {
                    first_playback: 0,
                    top_menu: 0xFFFF,
                    titles: Vec::new(),
                    video_format: 6,
                    frame_rate: 1,
                })
                .unwrap(),
            ),
            (
                NavFile::MovieObject,
                write_movie_objects(&[MovieObject {
                    resume_intention: false,
                    menu_call_mask: false,
                    title_search_mask: false,
                    commands: vec![NavCommand::play_pl(1)],
                }])
                .unwrap(),
            ),
            (
                NavFile::PlayList,
                write_mpls(&PlayList {
                    items: vec![PlayItem::default()],
                    ..PlayList::default()
                })
                .unwrap(),
            ),
            (NavFile::ClipInfo, clip),
        ];
        for (kind, data) in files {
            assert!(kind.is_whole(&data), "{kind:?}");
            for length in 0..data.len() {
                assert!(!kind.is_whole(&data[..length]), "{kind:?} cut at {length}");
            }
            let mut other = data.clone();
            other[0] = b'x';
            assert!(!kind.is_whole(&other), "{kind:?}");
            // An address past the end.
            let mut far = data.clone();
            far[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
            assert!(!kind.is_whole(&far), "{kind:?}");
        }
    }
}
