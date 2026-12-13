//! Where the GOPs of an MPEG-2 video elementary stream start, for placing chapters as Encore CS6 does.
//!
//! Encore puts a chapter on the first displayed frame of a GOP (docs/encore-behavior.md 7.1 and 9.9): the last
//! GOP start at or before the playhead, or the next one when a chapter is already there. A GOP's first displayed
//! frame is the number of frames the pictures coded before its header are shown for: an open GOP's leading B pictures
//! follow the I picture in the stream but are shown before it, and after every picture of the GOPs before. (M6.812: a
//! film DVD's four pictures are shown for five frames; counted by its pictures, such a file was a fifth too short on the
//! timeline, and its chapters and trims went to other scenes.)
//!
//! Written from ISO/IEC 13818-2 (start codes: sequence header `00 00 01 B3`, group `00 00 01 B8`, picture
//! `00 00 01 00`). Only streams that are used as they are have GOPs to respect; an asset that is transcoded gets
//! its GOPs from the transcode (which starts one at every chapter).

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::SystemTime;

use disccraft_psmux::es::FrameCounter;

/// The most GOP starts kept for one file (hours of video at one GOP every few frames).
const MAX_GOPS: usize = 4_000_000;
/// How much of a file's start is looked at to tell what it is: the zero bytes before a stream's first start code.
const MOST_ZEROS: u64 = 64 << 10;
/// How much of the file is read at a time.
const CHUNK: usize = 1 << 20;

/// The GOPs of one MPEG-2 video elementary stream.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Gops {
    /// The display frame each GOP starts on, in order.
    pub(crate) starts: Vec<i64>,
    /// How many frames the stream's pictures are shown for.
    pub(crate) frames: i64,
    /// How long one of its frames is, in 27 MHz units; 0 when it does not say.
    pub(crate) frame: i64,
}

impl Gops {
    /// The same, counted in frames of `frame` 27 MHz units: the timeline's, which are not the file's for video of an HD
    /// Blu-ray at another rate (two pictures of 59.94 a second are shown in a frame of the timeline).
    pub(crate) fn counted_in(self: &Arc<Self>, frame: i64) -> Arc<Self> {
        if self.frame <= 0 || frame <= 0 || self.frame == frame {
            return Arc::clone(self);
        }
        let count = |frames: i64| {
            let time = i128::from(frames) * i128::from(self.frame);
            let frame = i128::from(frame);
            i64::try_from((time + frame / 2) / frame).unwrap_or(i64::MAX)
        };
        let mut starts: Vec<i64> = self.starts.iter().map(|start| count(*start)).collect();
        starts.dedup();
        Arc::new(Self {
            starts,
            frames: count(self.frames),
            frame,
        })
    }
}

/// GOP starts of the files scanned so far. Every session of the process shares them ([`known`]): a file is scanned
/// once, by the thread that asks first or ahead of time ([`prefetch`]), and remembered on disk with its other facts
/// (M6.668), so a session opened later does not read the file through again.
#[derive(Default)]
pub(crate) struct GopCache;

impl GopCache {
    /// The display frame each GOP of the MPEG-2 video at `path` starts on, in order (an elementary stream, or the
    /// video of a program stream), or `None` when the file is neither (or cannot be read). When the file is being
    /// scanned ahead ([`prefetch`]), waits for that scan instead of reading the file a second time.
    #[allow(clippy::unused_self)]
    pub(crate) fn starts(&mut self, path: &Path) -> Option<Arc<Gops>> {
        known(path)
    }
}

/// A file as it is now: its size and time (a file is scanned again when either changes).
type Stamp = (u64, Option<SystemTime>);

/// What is known of a file's GOPs.
enum Entry {
    /// Being scanned (the flag is set and the condition told when the scan is done).
    Scanning(Stamp, Arc<(Mutex<bool>, Condvar)>),
    /// Scanned: its GOPs, or `None` for a file that is not an MPEG-2 video stream.
    Done(Stamp, Option<Arc<Gops>>),
}

static FILES: Mutex<Option<HashMap<PathBuf, Entry>>> = Mutex::new(None);

/// The name the GOP starts are remembered under on disk (`disccraft_transcode::store_blob`). ("gops1" had them counted in
/// pictures.)
const BLOB: &str = "gops2";

/// What the file's stamp is now; `None` for a file that cannot be read.
fn stamp_of(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.len(), metadata.modified().ok()))
}

/// What to do for `path` at `stamp`: the answer, a scan to wait for, or a scan to make (marked as being made).
enum Next {
    Answer(Option<Arc<Gops>>),
    Wait(Arc<(Mutex<bool>, Condvar)>),
    Scan(Arc<(Mutex<bool>, Condvar)>),
}

fn next(path: &Path, stamp: Stamp) -> Option<Next> {
    let mut files = FILES.lock().ok()?;
    let files = files.get_or_insert_with(HashMap::new);
    match files.get(path) {
        Some(Entry::Done(known, gops)) if *known == stamp => Some(Next::Answer(gops.clone())),
        Some(Entry::Scanning(known, done)) if *known == stamp => Some(Next::Wait(Arc::clone(done))),
        _ => {
            let done = Arc::new((Mutex::new(false), Condvar::new()));
            let _ = files.insert(
                path.to_path_buf(),
                Entry::Scanning(stamp, Arc::clone(&done)),
            );
            Some(Next::Scan(done))
        }
    }
}

/// The GOP starts of `path` ([`GopCache::starts`]): known, waited for, or scanned here.
pub(crate) fn known(path: &Path) -> Option<Arc<Gops>> {
    let stamp = stamp_of(path)?;
    // A scan that ends with the file changed under it is answered as it was found, and the next ask scans again.
    for _ in 0..2 {
        match next(path, stamp)? {
            Next::Answer(gops) => return gops,
            Next::Wait(done) => {
                let (finished, told) = &*done;
                let mut finished = finished.lock().ok()?;
                while !*finished {
                    finished = told.wait(finished).ok()?;
                }
            }
            Next::Scan(done) => return scan_and_note(path, stamp, &done),
        }
    }
    None
}

/// Starts scanning `path` for its GOPs on a thread of its own when they are not known yet (M6.668): a long MPEG-2
/// file is read through once when it is opened, not when a timeline first asks for its length or a chapter point
/// (that read held the window for seconds, a minute for a file of hours).
pub(crate) fn prefetch(path: &Path) {
    let Some(stamp) = stamp_of(path) else {
        return;
    };
    let Some(Next::Scan(done)) = next(path, stamp) else {
        return;
    };
    let owned = path.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("disccraft-gops".to_string())
        .spawn({
            let done = Arc::clone(&done);
            move || {
                let _ = scan_and_note(&owned, stamp, &done);
            }
        });
    if spawned.is_err() {
        // Nothing scans it: the next ask does.
        forget(path);
        finish(&done);
    }
}

/// Scans `path` (or takes what is remembered on disk), notes the result for `stamp`, and tells the waiters.
fn scan_and_note(path: &Path, stamp: Stamp, done: &(Mutex<bool>, Condvar)) -> Option<Arc<Gops>> {
    // A panic must not leave the waiters waiting.
    let gops = std::panic::catch_unwind(|| remembered_or_scanned(path))
        .ok()
        .flatten()
        .map(Arc::new);
    if let Ok(mut files) = FILES.lock() {
        let _ = files
            .get_or_insert_with(HashMap::new)
            .insert(path.to_path_buf(), Entry::Done(stamp, gops.clone()));
    }
    finish(done);
    gops
}

fn finish(done: &(Mutex<bool>, Condvar)) {
    if let Ok(mut finished) = done.0.lock() {
        *finished = true;
    }
    done.1.notify_all();
}

fn forget(path: &Path) {
    if let Ok(mut files) = FILES.lock()
        && let Some(files) = files.as_mut()
    {
        let _ = files.remove(path);
    }
}

/// The GOPs remembered on disk for the file as it is, else scanned (and remembered). M6.800: a file that is no MPEG-2
/// video stream by its first bytes has none, whatever was remembered of it before.
fn remembered_or_scanned(path: &Path) -> Option<Gops> {
    let mut file = File::open(path).ok()?;
    let kind = Kind::of(&mut file)?;
    if let Some(blob) = disccraft_transcode::cached_blob(BLOB, path)
        && let Some(remembered) = decode(&blob)
    {
        return remembered;
    }
    let gops = match kind {
        Kind::Program => scan_program_stream(file),
        Kind::Elementary => scan(file),
    };
    disccraft_transcode::store_blob(BLOB, path, &encode(gops.as_ref()));
    gops
}

/// The bytes GOPs are remembered as: `none`, or how many frames there are, how long one is, and the starts (64-bit little
/// endian).
fn encode(gops: Option<&Gops>) -> Vec<u8> {
    let Some(gops) = gops else {
        return b"none".to_vec();
    };
    let mut bytes = Vec::with_capacity(8 * (gops.starts.len() + 2));
    bytes.extend_from_slice(&gops.frames.to_le_bytes());
    bytes.extend_from_slice(&gops.frame.to_le_bytes());
    for start in &gops.starts {
        bytes.extend_from_slice(&start.to_le_bytes());
    }
    bytes
}

/// [`encode`] read back: `Some(None)` for a file found not to be a stream, `None` for bytes that are not a record.
fn decode(bytes: &[u8]) -> Option<Option<Gops>> {
    if bytes == b"none" {
        return Some(None);
    }
    if bytes.len() < 24 || !bytes.len().is_multiple_of(8) || bytes.len() / 8 > MAX_GOPS + 2 {
        return None;
    }
    let (chunks, _) = bytes.as_chunks::<8>();
    let mut numbers = chunks.iter().map(|chunk| i64::from_le_bytes(*chunk));
    let frames = numbers.next()?;
    let frame = numbers.next()?;
    let starts: Vec<i64> = numbers.collect();
    // Starts in order within the stream, as a scan gives them, from frame 0 on (M6.672: a record changed on disk
    // with a start before 0 put a chapter there).
    let ordered = starts.windows(2).all(|pair| pair.first() < pair.get(1));
    let from_zero = starts.first().is_none_or(|first| *first >= 0);
    // A second at most: no stream's frame is as long.
    let whole = frames >= 0 && (0..=27_000_000).contains(&frame);
    (whole && ordered && from_zero && starts.last().is_none_or(|last| *last <= frames)).then_some(
        Some(Gops {
            starts,
            frames,
            frame,
        }),
    )
}

/// Follows an MPEG-2 video elementary stream as its bytes come, noting where its GOPs start.
struct Scanner {
    starts: Vec<i64>,
    /// Finds the start codes, across the borders of what is fed, and counts the frames.
    counter: FrameCounter,
    first_code: bool,
    /// The stream is not one whose GOPs can be told (it does not begin with a sequence header, or has too many).
    failed: bool,
}

impl Scanner {
    fn new() -> Self {
        Self {
            starts: Vec::new(),
            counter: FrameCounter::default(),
            first_code: true,
            failed: false,
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        if self.failed {
            return;
        }
        for &byte in bytes {
            let Some(code) = self.counter.feed(byte) else {
                continue;
            };
            if self.first_code && code != 0xB3 {
                self.failed = true;
                return;
            }
            self.first_code = false;
            if code == 0xB8 {
                let start = self.frames();
                // (A group without a picture is none: the starts are in order, each once.)
                if self.starts.last() != Some(&start) {
                    if self.starts.len() >= MAX_GOPS {
                        self.failed = true;
                        return;
                    }
                    self.starts.push(start);
                }
            }
        }
    }

    /// The frames the pictures so far are shown for.
    fn frames(&self) -> i64 {
        i64::try_from(self.counter.frames()).unwrap_or(i64::MAX)
    }

    fn finish(self) -> Option<Gops> {
        (!self.failed && !self.starts.is_empty()).then(|| Gops {
            frames: self.frames(),
            frame: self.counter.frame_duration().unwrap_or(0),
            starts: self.starts,
        })
    }
}

impl std::io::Write for Scanner {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.feed(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Scans an MPEG-2 video elementary stream for its GOP starts. `None` unless the input begins with a sequence
/// header and has at least one GOP.
pub(crate) fn scan(mut input: impl Read) -> Option<Gops> {
    let mut scanner = Scanner::new();
    let mut buffer = vec![0_u8; CHUNK];
    loop {
        let read = match input.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        scanner.feed(buffer.get(..read)?);
        if scanner.failed {
            return None;
        }
    }
    scanner.finish()
}

/// Scans the video of an MPEG-2 program stream (a `.mpg` / `.vob`, which goes on a disc as it is when it fits:
/// M12.6) for its GOP starts, the same way.
pub(crate) fn scan_program_stream(input: impl Read) -> Option<Gops> {
    let mut scanner = Scanner::new();
    let mut input = std::io::BufReader::with_capacity(CHUNK, input);
    disccraft_psmux::demux::demux(&mut input, Some(&mut scanner), None, None).ok()?;
    scanner.finish()
}

/// The files whose GOPs can be read here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Program,
    Elementary,
}

impl Kind {
    /// What `file` is by its first bytes, and back to its start: a program stream, or an elementary stream, which
    /// begins with a sequence header (zero bytes may come before its start code: 13818-2 5.2.3). `None` for any other
    /// file. M6.800: an MP4, a Matroska file or an AVI was read through as an elementary stream, and was taken for one
    /// when the first three bytes 00 00 01 anywhere in it happened to have a B3 after them (the length of a picture of
    /// 435 bytes in an MP4, say): its chapters then went to the starts of GOPs that were not there.
    fn of(file: &mut File) -> Option<Self> {
        use std::io::{Seek, SeekFrom};
        let mut head = Vec::new();
        let _ = file.by_ref().take(MOST_ZEROS).read_to_end(&mut head).ok()?;
        let _ = file.seek(SeekFrom::Start(0)).ok()?;
        if disccraft_psmux::demux::is_program_stream(&head) {
            return Some(Self::Program);
        }
        let zeros = head.iter().take_while(|&&byte| byte == 0).count();
        let after = head.get(zeros..)?;
        (zeros >= 2 && after.starts_with(&[0x01, 0xB3])).then_some(Self::Elementary)
    }
}

/// The frame a chapter asked for at `frame` goes to: the last GOP start at or before it, or — when a chapter
/// already sits there (`taken`) — the next GOP start. `None` when no GOP start is free.
pub(crate) fn chapter_frame(
    starts: &[i64],
    frame: i64,
    taken: impl Fn(i64) -> bool,
) -> Option<i64> {
    let after = starts.partition_point(|start| *start <= frame);
    let at = after
        .checked_sub(1)
        .and_then(|index| starts.get(index).copied());
    match at {
        Some(start) if !taken(start) => Some(start),
        _ => starts.get(after).copied().filter(|start| !taken(*start)),
    }
}

#[cfg(test)]
mod tests {
    use super::{Gops, Kind, chapter_frame, decode, encode, known, prefetch, scan};

    /// A stream of start codes: sequence header, then per GOP a group header and `pictures` picture headers.
    fn stream(gops: &[usize]) -> Vec<u8> {
        let mut out = vec![0, 0, 1, 0xB3, 0x2D, 0x01, 0xE0];
        for pictures in gops {
            out.extend_from_slice(&[0, 0, 1, 0xB8, 0x00, 0x08]);
            for _ in 0..*pictures {
                out.extend_from_slice(&[
                    0, 0, 1, 0x00, 0x00, 0x0F, 0xFF, 0xF8, 0, 0, 1, 0x01, 0x12,
                ]);
            }
        }
        out
    }

    #[test]
    fn gop_starts_are_the_pictures_before_each_group() {
        // Encore CS6, PAL clip with GOPs of 12 whose first GOP is closed (I P B B P B B P B B = 10 pictures) and
        // the others open: chapters went to frames 10, 22, 34, … (two frames before each I picture).
        let gops = scan(stream(&[10, 12, 12]).as_slice());
        assert_eq!(
            gops.as_ref().map(|gops| gops.starts.clone()),
            Some(vec![0, 10, 22])
        );
        assert_eq!(gops.map(|gops| (gops.frames, gops.frame)), Some((34, 0)));
        // Not a video elementary stream, and one without a GOP header.
        assert_eq!(scan(&[0_u8, 0, 1, 0xBA, 0, 0, 1, 0xB8][..]), None);
        assert_eq!(scan(&[0_u8, 0, 1, 0xB3, 0, 0, 1, 0x00][..]), None);
        assert_eq!(scan(&[][..]), None);
    }

    /// M6.812: frames are counted, not pictures: film with soft pulldown has four pictures in five of them. In a
    /// timeline of another rate, the frames are its own.
    #[test]
    fn gops_are_counted_in_frames() {
        let mut film = vec![0, 0, 1, 0xB3, 0x2D, 0x01, 0xE0, 0x24];
        for picture in 0..24 {
            if picture % 12 == 0 {
                film.extend_from_slice(&[0, 0, 1, 0xB8, 0, 8, 0, 0x40]);
            }
            let flags = [0x82, 0, 0x02, 0x80][picture % 4];
            film.extend_from_slice(&[0, 0, 1, 0, 0, 0x0F, 0xFF, 0xF8]);
            film.extend_from_slice(&[0, 0, 1, 0xB5, 0x8F, 0xFF, 0xF3, flags, 0x80]);
        }
        let gops = std::sync::Arc::new(scan(film.as_slice()).unwrap());
        assert_eq!(
            *gops,
            Gops {
                starts: vec![0, 15],
                frames: 30,
                frame: 900_900,
            }
        );
        assert!(std::sync::Arc::ptr_eq(&gops, &gops.counted_in(900_900)));
        // 59.94 frames a second on a timeline of 29.97, and 25 on one of 29.97.
        let of = |frame: i64| {
            std::sync::Arc::new(Gops {
                starts: vec![0, 1, 15, 250],
                frames: 500,
                frame,
            })
        };
        assert_eq!(
            *of(450_450).counted_in(900_900),
            Gops {
                starts: vec![0, 1, 8, 125],
                frames: 250,
                frame: 900_900,
            }
        );
        assert_eq!(of(1_080_000).counted_in(900_900).frames, 599);
        assert_eq!(of(0).counted_in(900_900).frames, 500);
    }

    #[test]
    fn a_chapter_goes_to_the_gop_before_it_or_the_next_free_one() {
        // NTSC clip with a GOP every 13 frames, as measured in Encore CS6.
        let starts: Vec<i64> = (0..10).map(|gop| gop * 13).collect();
        let free = |_: i64| false;
        assert_eq!(chapter_frame(&starts, 13, free), Some(13));
        assert_eq!(chapter_frame(&starts, 25, free), Some(13));
        assert_eq!(chapter_frame(&starts, 26, free), Some(26));
        // The GOP before is taken (the first chapter sits on frame 0): the next one.
        assert_eq!(chapter_frame(&starts, 5, |frame| frame == 0), Some(13));
        assert_eq!(chapter_frame(&starts, 30, |frame| frame == 26), Some(39));
        // Both taken, or past the last GOP with it taken: nowhere.
        assert_eq!(
            chapter_frame(&starts, 30, |frame| frame == 26 || frame == 39),
            None
        );
        assert_eq!(chapter_frame(&starts, 500, |frame| frame == 117), None);
        assert_eq!(chapter_frame(&starts, 500, free), Some(117));
    }

    /// The video packed in a program stream (a `.mpg` / `.vob`) has the same GOP starts as the stream alone.
    #[test]
    fn a_program_streams_video_is_scanned_like_the_stream_alone() {
        let video = stream(&[3, 2, 4]);
        // Pack the stream into PES packets of five bytes, each after a pack header.
        let mut packed = Vec::new();
        for chunk in video.chunks(5) {
            packed.extend_from_slice(&[0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8]);
            let length = u16::try_from(3 + chunk.len()).unwrap_or(0);
            packed.extend_from_slice(&[0, 0, 1, 0xE0]);
            packed.extend_from_slice(&length.to_be_bytes());
            packed.extend_from_slice(&[0x81, 0, 0]);
            packed.extend_from_slice(chunk);
        }
        assert_eq!(
            super::scan_program_stream(packed.as_slice()),
            scan(video.as_slice())
        );
        assert!(scan(video.as_slice()).is_some());
    }

    /// M6.668: the bytes GOPs are remembered as on disk read back as they were; anything else is not taken.
    #[test]
    fn remembered_gops_read_back() {
        let gops = Gops {
            starts: vec![0, 10, 22],
            frames: 34,
            frame: 900_900,
        };
        assert_eq!(decode(&encode(Some(&gops))), Some(Some(gops)));
        assert_eq!(decode(&encode(None)), Some(None));
        assert_eq!(decode(b"nonsense"), None);
        assert_eq!(decode(&[0_u8; 12]), None);
        // Starts out of order, or past the frame count.
        for numbers in [&[5_i64, 0, 3, 1][..], &[5, 0, 9]] {
            let bytes: Vec<u8> = numbers.iter().flat_map(|n| n.to_le_bytes()).collect();
            assert_eq!(decode(&bytes), None);
        }
    }

    /// M6.672: a record changed on disk is refused or read as a sane one, whatever its bytes: starts from 0, in
    /// order, within the frame count; a record longer than the most GOPs kept is refused before it is read.
    #[test]
    fn hostile_records_are_refused_or_sane() {
        let record = |numbers: &[i64]| -> Vec<u8> {
            numbers
                .iter()
                .flat_map(|number| number.to_le_bytes())
                .collect()
        };
        assert_eq!(decode(&record(&[10, 0, -3, 4])), None);
        assert_eq!(decode(&record(&[10, 0, i64::MIN, 0])), None);
        assert_eq!(decode(&record(&[-1, 0, 0])), None);
        assert_eq!(decode(&record(&[10, -1, 0])), None);
        assert_eq!(decode(&record(&[10, i64::MAX, 0])), None);
        assert_eq!(decode(&record(&[10, 900_900])), None);
        assert_eq!(
            decode(&record(&[i64::MAX, 1, 0, i64::MAX])),
            Some(Some(Gops {
                starts: vec![0, i64::MAX],
                frames: i64::MAX,
                frame: 1,
            }))
        );
        assert_eq!(decode(&vec![0_u8; 8 * (super::MAX_GOPS + 3)]), None);
        assert_eq!(decode(b"none\0"), None);
        assert_eq!(decode(&[]), None);
        // Random records of every length up to a few hundred bytes.
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..20_000 {
            let length = usize::try_from(next() % 400).unwrap();
            let mut bytes: Vec<u8> = (0..length).map(|_| (next() & 0xFF) as u8).collect();
            // Half of them made of small numbers, which more often read as a record.
            if next() % 2 == 0 {
                bytes = (0..length / 8)
                    .flat_map(|_| i64::try_from(next() % 64).unwrap().to_le_bytes())
                    .collect();
            }
            if let Some(Some(gops)) = decode(&bytes) {
                assert!(gops.frames >= 0);
                assert!(gops.starts.first().is_some_and(|first| *first >= 0));
                assert!(
                    gops.starts
                        .windows(2)
                        .all(|pair| pair.first() < pair.get(1))
                );
                assert!(gops.starts.last().is_some_and(|last| *last <= gops.frames));
            }
        }
    }

    /// M6.800: a file is a program stream or an elementary stream by its first bytes; a sequence header further on makes
    /// it none, and neither does a box of an MP4 whose length starts with 00 00 01 or is 1 (its length follows).
    #[test]
    fn only_streams_have_gops() {
        let dir = disccraft_test_support::TempDir::new("gops-kind").unwrap();
        let path = dir.path().join("file");
        let gops = stream(&[3, 2]);
        let zeros = |count: usize| [&vec![0; count][..], &gops].concat();
        for (bytes, kind) in [
            (gops.clone(), Some(Kind::Elementary)),
            (zeros(1), Some(Kind::Elementary)),
            (zeros(60_000), Some(Kind::Elementary)),
            (
                vec![0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1],
                Some(Kind::Program),
            ),
            (zeros(70_000), None),
            ([&b"\0\0\x01\xB4ftypisom"[..], &gops].concat(), None),
            ([&b"\0\0\0\x01mdat\0\0\0\0"[..], &gops].concat(), None),
            ([&[0x47], &gops[..]].concat(), None),
            (gops[1..].to_vec(), None),
            (gops[..3].to_vec(), None),
            (vec![0; 100_000], None),
            (Vec::new(), None),
        ] {
            std::fs::write(&path, &bytes).unwrap();
            let mut file = std::fs::File::open(&path).unwrap();
            let head = &bytes[..bytes.len().min(16)];
            assert_eq!(Kind::of(&mut file), kind, "{head:02X?}");
            if kind != Some(Kind::Program) {
                let found = known(&path).map(|gops| gops.starts.clone());
                assert_eq!(found, kind.map(|_| vec![0, 3]), "{head:02X?}");
            }
        }
    }

    /// M6.668: a file is scanned once for every session of the process; a file that changes is scanned again.
    #[test]
    fn a_file_is_scanned_once_until_it_changes() {
        let dir = disccraft_test_support::TempDir::new("gops-once").unwrap();
        let path = dir.path().join("clip.m2v");
        std::fs::write(&path, stream(&[3, 2, 4])).unwrap();
        let first = known(&path).unwrap();
        assert_eq!(first.starts, vec![0, 3, 5]);
        // The same answer, the same allocation: not scanned again.
        assert!(std::sync::Arc::ptr_eq(&first, &known(&path).unwrap()));
        std::fs::write(&path, stream(&[2, 2])).unwrap();
        assert_eq!(known(&path).map(|gops| gops.frames), Some(4));
    }

    /// M6.668: GOPs read ahead ([`prefetch`]) answer the asks that come after, without the file being read on the
    /// asking thread (here: its bytes are replaced, its size and time kept, and the answer is still the one read
    /// ahead).
    #[test]
    fn gops_read_ahead_answer_without_reading_the_file() {
        let dir = disccraft_test_support::TempDir::new("gops-ahead").unwrap();
        let path = dir.path().join("long.m2v");
        let bytes = stream(&[12, 12, 12, 12]);
        std::fs::write(&path, &bytes).unwrap();
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        prefetch(&path);
        // Waits for the scan ahead (or makes it, when it has not started).
        let ahead = known(&path).unwrap();
        // Same size and time, other bytes: a scan now would find no stream.
        std::fs::write(&path, vec![0xFF_u8; bytes.len()]).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(modified).unwrap();
        drop(file);
        assert!(std::sync::Arc::ptr_eq(&ahead, &known(&path).unwrap()));
        assert_eq!(ahead.starts, vec![0, 12, 24, 36]);
    }
}
