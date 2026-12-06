//! What a Matroska file's header says of its video, read without opening the file as media (M12.16).
//!
//! Opening a Matroska file as media reads through all of it to index its frames: half a minute for a file of
//! tens of gigabytes. Its length, frame size and frame rate are in the header at its front.

use std::path::Path;

use craft_media::ReadSeekSource;
use craft_media::matroska::{Codec, MkvFile, OpenOptions, TrackKind, ebml, element_ids, open_with};

use crate::VideoProbe;

/// The frame rates a frame duration in nanoseconds is taken for when it is within a ten-thousandth of one.
const RATES: [(u32, u32); 8] = [
    (24_000, 1001),
    (24, 1),
    (25, 1),
    (30_000, 1001),
    (30, 1),
    (50, 1),
    (60_000, 1001),
    (60, 1),
];

/// The video of the Matroska file `path` from its header; `None` for another kind of file, one without H.264
/// video, or a header that leaves out the length, the size or the frame duration (it is then opened as media).
pub(crate) fn quick(path: &Path) -> Option<VideoProbe> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut magic = [0u8; 4];
    std::io::Read::read_exact(&mut file, &mut magic).ok()?;
    if magic != [0x1A, 0x45, 0xDF, 0xA3] {
        return None;
    }
    std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(0)).ok()?;
    let source = ReadSeekSource::new(file).ok()?;
    let options = OpenOptions {
        index: false,
        verify_crc: false,
        index_limit: None,
    };
    let mkv = open_with(source, &options).ok()?;
    let track = mkv.tracks.get(mkv.track_of_kind(TrackKind::Video)?)?;
    // The video the media reader is known to open; anything else is left to it to accept or refuse.
    if !matches!(track.codec, Codec::Avc { .. }) || !track.encodings.is_empty() {
        return None;
    }
    let video = track.video.as_ref()?;
    let (width, height) = (video.pixel_width, video.pixel_height);
    // The segment's Duration covers every track, from the segment's time 0: the picture's own end when its sound
    // runs on, less the time of the file's first block when its times do not start at 0 (M6.666).
    let whole = mkv.duration_ns()?;
    let index = mkv.track_of_kind(TrackKind::Video)?;
    let mut file = std::fs::File::open(path).ok();
    let end = file
        .as_mut()
        .and_then(|file| video_end_ns(file, &mkv, index))
        .map_or(whole, |end| end.min(whole));
    let start = file
        .as_mut()
        .and_then(|file| first_block_ns(file, &mkv, index))
        .unwrap_or(0);
    let seconds = end.saturating_sub(start) as f64 / 1e9;
    let fps = rate(track.default_duration_ns?)?;
    if width == 0 || height == 0 || !seconds.is_finite() || seconds <= 0.0 {
        return None;
    }
    Some(VideoProbe {
        seconds,
        width,
        height,
        fps,
        wide: crate::is_wide(width, height, video.pixel_aspect()),
        has_audio: mkv.track_of_kind(TrackKind::Audio).is_some(),
    })
}

/// How long the picture of the Matroska file `path` plays, in nanoseconds: from the file's first block of any track
/// (where the media reader starts it: [`first_block_ns`], 0 when it cannot be read) to the picture's end
/// ([`video_end_ns`]); `None` for another kind of file, a file without video, or one whose end cannot be found from
/// its tail.
pub(crate) fn picture_length_ns(path: &Path) -> Option<u64> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut magic = [0u8; 4];
    std::io::Read::read_exact(&mut file, &mut magic).ok()?;
    if magic != [0x1A, 0x45, 0xDF, 0xA3] {
        return None;
    }
    let header = std::fs::File::open(path).ok()?;
    let options = OpenOptions {
        index: false,
        verify_crc: false,
        index_limit: None,
    };
    let mkv = open_with(ReadSeekSource::new(header).ok()?, &options).ok()?;
    let track = mkv.track_of_kind(TrackKind::Video)?;
    let end = video_end_ns(&mut file, &mkv, track)?;
    let start = first_block_ns(&mut file, &mkv, track).unwrap_or(0);
    end.checked_sub(start).filter(|length| *length > 0)
}

/// Most bytes [`video_end_ns`] reads from the cluster of the video's last keyframe on: its last group of pictures
/// and the sound that runs on after the picture (a minute of 40 Mbit/s video is 300 MB). A longer tail is not read.
const MOST_TAIL: u64 = 512 * 1024 * 1024;

/// The largest cluster [`video_end_ns`] reads whole.
const MOST_CLUSTER: u64 = 64 * 1024 * 1024;

/// The bytes an element's ID and size take at most (a 4-byte ID and an 8-byte size).
const MOST_HEADER: usize = 12;

/// The most top-level elements [`scan`] steps over (M6.672): a real tail is a few thousand Clusters at most (one every
/// few seconds or megabytes), while a tail of tiny elements would take a read of the file for each of hundreds of
/// millions of them.
const MOST_ELEMENTS: usize = 100_000;

/// When the video track `track` of the Matroska file `mkv` (opened from `file`) ends, in nanoseconds: the end of its
/// last block (its time plus its BlockDuration, or the track's DefaultDuration, or the step between its last two
/// blocks), read from the cluster the Cues give for its last keyframe to the end of the segment (RFC 9559: a
/// Cluster's Timestamp, then SimpleBlocks and BlockGroups whose Block starts with its track number and a signed
/// 16-bit time relative to the cluster's). The segment's Duration covers every track, so sound that runs on after
/// the picture made a clip that much longer than its picture (M6.666, a tester's two clips joined with about five
/// seconds more). `None` when the Cues name no cluster of the track, a cluster has no known size, or the tail is
/// longer than [`MOST_TAIL`]: the caller keeps the segment's Duration then.
pub(crate) fn video_end_ns(file: &mut std::fs::File, mkv: &MkvFile, track: usize) -> Option<u64> {
    let number = mkv.tracks.get(track)?.number;
    let from = mkv.cues.iter().rev().find_map(|point| {
        point
            .positions
            .iter()
            .find(|position| position.track == number)
            .map(|position| position.cluster_position)
    })?;
    let blocks = scan(
        file,
        mkv,
        track,
        mkv.segment_data_start.checked_add(from)?,
        false,
    )?;
    blocks
        .end()
        .and_then(|end| end.checked_mul(mkv.info.timestamp_scale.max(1)))
}

/// When the Matroska file `mkv` starts, in nanoseconds of the segment: its earliest block of any track, in the first
/// cluster that has a block of video track `track` (the media reader plays a file from its first block: a picture
/// that starts after the sound shows its first frame until then). A file whose times do not start at 0 (a camera's
/// second file, a recording cut out of a longer one) has the segment's Duration counted from 0 but starts later
/// (M6.666). `None` when no cluster can be read.
pub(crate) fn first_block_ns(file: &mut std::fs::File, mkv: &MkvFile, track: usize) -> Option<u64> {
    let blocks = scan(file, mkv, track, mkv.first_cluster?, true)?;
    u64::try_from(blocks.first?)
        .ok()?
        .checked_mul(mkv.info.timestamp_scale.max(1))
}

/// The blocks of video track `track` in the clusters from offset `from` to the end of the segment, or (`first`) to
/// the first cluster that has one; `None` when an element cannot be read, a cluster has no known size, is larger
/// than [`MOST_CLUSTER`] or runs past the end of the file (M6.672: its buffer is not made then), or more than
/// [`MOST_TAIL`] bytes or [`MOST_ELEMENTS`] elements would be read.
fn scan(
    file: &mut std::fs::File,
    mkv: &MkvFile,
    track: usize,
    from: u64,
    first: bool,
) -> Option<LastBlocks> {
    let number = mkv.tracks.get(track)?.number;
    let scale = mkv.info.timestamp_scale.max(1);
    let frame = mkv
        .tracks
        .get(track)?
        .default_duration_ns
        .map(|ns| ns / scale);
    let file_end = file.metadata().ok()?.len();
    let mut blocks = LastBlocks::default();
    let mut at = from;
    let mut elements = 0_usize;
    while at < mkv.segment_end {
        elements += 1;
        if at - from > MOST_TAIL || elements > MOST_ELEMENTS {
            return None;
        }
        let mut head = [0u8; MOST_HEADER];
        let read = read_at(file, at, &mut head)?;
        let head = head.get(..read)?;
        let (id, id_len) = ebml::read_id(head)?;
        let (size, size_len) = ebml::read_size(head.get(id_len..)?)?;
        let size = size.known()?;
        let body = at.checked_add((id_len + size_len) as u64)?;
        if id == element_ids::CLUSTER {
            if size > MOST_CLUSTER || body.checked_add(size)? > file_end {
                return None;
            }
            let mut cluster = vec![0u8; usize::try_from(size).ok()?];
            if read_at(file, body, &mut cluster)? != cluster.len() {
                return None;
            }
            blocks.read_cluster(&cluster, number, frame)?;
            if first && blocks.last.is_some() {
                break;
            }
        }
        at = body.checked_add(size)?;
    }
    Some(blocks)
}

/// Reads `buffer.len()` bytes (fewer at the end of the file) at `offset`; how many were read.
fn read_at(file: &mut std::fs::File, offset: u64, buffer: &mut [u8]) -> Option<usize> {
    use std::io::{Read, Seek, SeekFrom};
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(buffer.get_mut(filled..)?) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(_) => return None,
        }
    }
    Some(filled)
}

/// The blocks found so far, in the segment's timestamp units: the earliest start of any track's, and of one track's the
/// latest start, the one before it and the latest end that a block's own or the track's frame length gives.
#[derive(Default)]
struct LastBlocks {
    first: Option<i64>,
    last: Option<i64>,
    before: Option<i64>,
    end: Option<i64>,
}

impl LastBlocks {
    /// The blocks of track `number` in a cluster's body; `None` when an element in it cannot be read.
    fn read_cluster(&mut self, cluster: &[u8], number: u64, frame: Option<u64>) -> Option<()> {
        let mut time = 0_i64;
        for (id, body) in Children::of(cluster) {
            let body = body?;
            match id {
                element_ids::TIMESTAMP => time = i64::try_from(ebml::uint(body)).ok()?,
                element_ids::SIMPLE_BLOCK => self.note(body, time, number, frame),
                element_ids::BLOCK_GROUP => {
                    let (mut block, mut duration) = (None, None);
                    for (id, child) in Children::of(body) {
                        match id {
                            element_ids::BLOCK => block = Some(child?),
                            element_ids::BLOCK_DURATION => duration = Some(ebml::uint(child?)),
                            _ => {}
                        }
                    }
                    if let Some(block) = block {
                        self.note(block, time, number, duration.or(frame));
                    }
                }
                _ => {}
            }
        }
        Some(())
    }

    /// A block (its track number, then its time relative to the cluster's `time`): the earliest of any track's, and
    /// one of track `number`, `length` units long when that is known.
    fn note(&mut self, block: &[u8], time: i64, number: u64, length: Option<u64>) {
        let Some((track, len, _)) = ebml::read_vint(block) else {
            return;
        };
        let Some(&[high, low]) = block.get(len..len + 2) else {
            return;
        };
        let start = time.saturating_add(i64::from(i16::from_be_bytes([high, low])));
        self.first = Some(self.first.map_or(start, |first| first.min(start)));
        if track != number {
            return;
        }
        if self.last.is_none_or(|last| start > last) {
            self.before = self.last;
            self.last = Some(start);
        } else if self.before.is_none_or(|before| start > before) {
            self.before = Some(start);
        }
        if let Some(length) = length.and_then(|length| i64::try_from(length).ok()) {
            let end = start.saturating_add(length);
            self.end = Some(self.end.map_or(end, |known| known.max(end)));
        }
    }

    /// Where the track's last block ends; its start plus the step from the one before when no length is known.
    fn end(&self) -> Option<u64> {
        let last = self.last?;
        let end = match self.end {
            Some(end) => end.max(last),
            // M6.672: blocks of clusters far apart (a Timestamp near the largest one after a block before 0) do not
            // overflow the step.
            None => {
                last.saturating_add(self.before.map_or(0, |before| last.saturating_sub(before)))
            }
        };
        u64::try_from(end).ok()
    }
}

/// The child elements of a master element's body: each one's ID and its body (`None` when its size is unknown or
/// runs past the end).
struct Children<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Children<'a> {
    fn of(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }
}

impl<'a> Iterator for Children<'a> {
    type Item = (u32, Option<&'a [u8]>);

    fn next(&mut self) -> Option<Self::Item> {
        let rest = self.data.get(self.at..).filter(|rest| !rest.is_empty())?;
        let (id, id_len) = ebml::read_id(rest)?;
        let Some((size, size_len)) = rest.get(id_len..).and_then(ebml::read_size) else {
            self.at = self.data.len();
            return Some((id, None));
        };
        let start = id_len + size_len;
        let body = size
            .known()
            .and_then(|size| usize::try_from(size).ok())
            .and_then(|size| rest.get(start..start.checked_add(size)?));
        match body {
            Some(body) => self.at += start + body.len(),
            None => self.at = self.data.len(),
        }
        Some((id, body))
    }
}

/// Frames a second of a frame duration in nanoseconds: a usual rate it is close to, else as it divides.
fn rate(duration_ns: u64) -> Option<f64> {
    if duration_ns == 0 {
        return None;
    }
    let fps = 1e9 / duration_ns as f64;
    Some(
        RATES
            .iter()
            .map(|&(num, den)| f64::from(num) / f64::from(den))
            .find(|usual| (usual - fps).abs() <= usual * 1e-4)
            .unwrap_or(fps),
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing)]

    use std::time::{Duration, Instant};

    use disccraft_test_support::TempDir;

    use super::{LastBlocks, picture_length_ns, quick, rate};
    use crate::test_mkv;

    /// An element: its 1-byte ID, a 1-byte size and its body.
    fn element(id: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![id, 0x80 | u8::try_from(body.len()).unwrap_or(0)];
        out.extend_from_slice(body);
        out
    }

    /// A block's head: its track number (1-byte vint), its 16-bit time relative to the cluster's, flags.
    fn block(track: u8, time: i16) -> Vec<u8> {
        let mut out = vec![0x80 | track];
        out.extend_from_slice(&time.to_be_bytes());
        out.push(0x80);
        out.extend_from_slice(&[0, 0, 0]);
        out
    }

    /// M6.666: the video track's last block is found among the sound's blocks after it: in a SimpleBlock with the
    /// track's frame length, in a BlockGroup with its own BlockDuration, and from the step between the last two
    /// blocks when no length is known. Another track's later blocks do not count.
    #[test]
    fn the_video_ends_at_its_last_blocks_end() {
        let cluster = |time: u8, blocks: &[Vec<u8>]| {
            let mut body = element(0xE7, &[time]);
            for block in blocks {
                body.extend_from_slice(block);
            }
            body
        };
        let simple = |track, time| element(0xA3, &block(track, time));
        let group = |track, time, duration: u8| {
            let mut body = element(0xA1, &block(track, time));
            body.extend_from_slice(&element(0x9B, &[duration]));
            element(0xA0, &body)
        };
        // Video (track 1) at 100 + 0, 33, 67; sound (track 2) running on to 100 + 120.
        let first = cluster(
            100,
            &[
                simple(1, 0),
                simple(2, 0),
                simple(1, 33),
                simple(1, 67),
                simple(2, 120),
            ],
        );
        let mut blocks = LastBlocks::default();
        assert_eq!(blocks.read_cluster(&first, 1, Some(33)), Some(()));
        assert_eq!(blocks.end(), Some(200));
        assert_eq!(blocks.first, Some(100));
        // A later cluster of sound only changes nothing; a BlockGroup's own duration counts.
        let sound = cluster(200, &[simple(2, 0), simple(2, 50)]);
        assert_eq!(blocks.read_cluster(&sound, 1, Some(33)), Some(()));
        assert_eq!(blocks.end(), Some(200));
        let grouped = cluster(150, &[group(1, 50, 40)]);
        assert_eq!(blocks.read_cluster(&grouped, 1, Some(33)), Some(()));
        assert_eq!(blocks.end(), Some(240));
        // Without any length: the step from the block before.
        let mut stepped = LastBlocks::default();
        assert_eq!(stepped.read_cluster(&first, 1, None), Some(()));
        assert_eq!(stepped.end(), Some(201));
        // An element running past its cluster is not read.
        let mut broken = first.clone();
        broken.truncate(first.len() - 2);
        assert_eq!(
            LastBlocks::default().read_cluster(&broken, 1, Some(33)),
            None
        );
    }

    /// M6.672: blocks in clusters far apart (a Timestamp near the largest one after a block before 0) give the end
    /// of the last one without overflowing the step between them (it panicked in a debug build).
    #[test]
    fn far_apart_block_times_do_not_overflow() {
        let early = [element(0xE7, &[0]), element(0xA3, &block(1, i16::MIN))].concat();
        let late = [
            element(0xE7, &i64::MAX.to_be_bytes()),
            element(0xA3, &block(1, 0)),
        ]
        .concat();
        let mut blocks = LastBlocks::default();
        assert_eq!(blocks.read_cluster(&early, 1, None), Some(()));
        assert_eq!(blocks.read_cluster(&late, 1, None), Some(()));
        assert_eq!(blocks.end(), Some(i64::MAX as u64));
        assert_eq!(blocks.first, Some(i64::from(i16::MIN)));
    }

    /// The file the hostile-input tests start from reads as its picture: five frames of 40 ms from 0, though its
    /// sound runs on to 480 ms and its Duration says so.
    #[test]
    fn the_test_file_reads_as_its_picture() {
        let dir = TempDir::new("mkv-probe-usual").unwrap();
        let path = dir.path().join("usual.mkv");
        std::fs::write(&path, test_mkv::usual()).unwrap();
        assert_eq!(picture_length_ns(&path), Some(200_000_000));
    }

    /// M6.672: a tail of more top-level elements than a real file has is not walked one read at a time (each tiny
    /// element took a read of the file): the length is left to the segment's Duration.
    #[test]
    fn a_tail_of_countless_tiny_elements_is_not_walked() {
        let dir = TempDir::new("mkv-probe-tiny").unwrap();
        let path = dir.path().join("tiny.mkv");
        let mut spec_tail = Vec::new();
        for _ in 0..150_000 {
            // Void elements of no body.
            spec_tail.extend_from_slice(&[0xEC, 0x80]);
        }
        let bytes = test_mkv::file(&test_mkv::Spec {
            frames: (0u8..5)
                .map(|_| test_mkv::png(&[0, 0, 0, 0, 0, 0]))
                .collect(),
            sound_ms: 480,
            cluster_ms: 0,
            duration_ms: 480.0,
            tail: spec_tail,
        });
        std::fs::write(&path, bytes).unwrap();
        let started = Instant::now();
        assert_eq!(picture_length_ns(&path), None);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// M6.672: every corruption of a small Matroska file (each truncation, each byte set to the values that make
    /// sizes and IDs odd, random changes) is read without a panic, in bounded time, and what comes back is sane.
    #[test]
    fn hostile_matroska_files_are_read_safely() {
        let dir = TempDir::new("mkv-probe-hostile").unwrap();
        let path = dir.path().join("hostile.mkv");
        let bytes = test_mkv::usual();
        let mut lengths = 0_usize;
        for case in test_mkv::corruptions(&bytes, 1_000, 0x6d6b_7670) {
            std::fs::write(&path, &case).unwrap();
            let started = Instant::now();
            let length = picture_length_ns(&path);
            let probe = quick(&path);
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "a corrupted file of {} bytes took {:?}",
                case.len(),
                started.elapsed()
            );
            if let Some(length) = length {
                assert!(length > 0);
                lengths += 1;
            }
            if let Some(probe) = probe {
                assert!(probe.seconds.is_finite() && probe.seconds > 0.0);
            }
        }
        // Many corruptions leave the tail readable.
        assert!(lengths > 0);
    }

    #[test]
    fn frame_durations_become_usual_rates() {
        // Matroska's 29.97: 33,366,667 ns (also written 33,367,000).
        for duration in [33_366_667, 33_367_000, 33_366_666] {
            assert_eq!(rate(duration), Some(30_000.0 / 1001.0));
        }
        assert_eq!(rate(40_000_000), Some(25.0));
        assert_eq!(rate(41_708_333), Some(24_000.0 / 1001.0));
        assert_eq!(rate(16_683_333), Some(60_000.0 / 1001.0));
        // An unusual rate is kept.
        assert_eq!(rate(100_000_000), Some(10.0));
        assert_eq!(rate(0), None);
    }
}
