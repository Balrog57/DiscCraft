//! The groups of pictures (GOPs) of an MPEG-2 (or MPEG-1) video that goes on a disc as it is, read out of its file once.
//!
//! Where they start is asked for by the timeline (chapters and trims go to them), how long they are by the check of what a
//! DVD takes, where they are by the build, and whether the pictures change on the way ([`crate::other_kinds`]) by both.
//! M6.1033: each of them read a long file through for itself. One reading answers all of them now, on a thread of its own
//! when it is made ahead ([`read_groups_ahead`]), and is remembered on disk with the file's other facts (M6.668).
//!
//! A GOP's first displayed frame is the number of frames the pictures coded before its header are shown for: an open
//! GOP's leading B pictures follow the I picture in the stream but are shown before it, and after every picture of the
//! GOPs before. (M6.812: a film DVD's four pictures are shown for five frames.)
//!
//! Written from ISO/IEC 13818-2 (start codes: sequence header `00 00 01 B3`, group `00 00 01 B8`, picture
//! `00 00 01 00`).

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::SystemTime;

use disccraft_psmux::es::FrameCounter;

use crate::picture_kinds::Changes;

/// The most GOPs kept for one file (hours of video at one GOP every few frames).
const MAX_GOPS: usize = 4_000_000;
/// The most parts of another kind read back from a record.
const MAX_PARTS: usize = 100_000;
/// How much of a file's start is looked at to tell what it is: the zero bytes before a stream's first start code.
const MOST_ZEROS: u64 = 64 << 10;
/// How much of the file is read at a time.
const CHUNK: usize = 1 << 20;

/// Where the GOPs of a video start, as the timeline counts them.
#[derive(Debug, PartialEq, Eq)]
pub struct Gops {
    /// The display frame each GOP starts on, in order.
    pub starts: Vec<i64>,
    /// How many frames the stream's pictures are shown for.
    pub frames: i64,
    /// How long one of its frames is, in 27 MHz units; 0 when it does not say.
    pub frame: i64,
}

impl Gops {
    /// The same, counted in frames of `frame` 27 MHz units: the timeline's, which are not the file's for video of an HD
    /// Blu-ray at another rate (two pictures of 59.94 a second are shown in a frame of the timeline).
    #[must_use]
    pub fn counted_in(self: &Arc<Self>, frame: i64) -> Arc<Self> {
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

/// What reading an MPEG-2 video through tells.
#[derive(Debug, PartialEq)]
pub struct Groups {
    /// Where its GOPs start, in frames.
    pub gops: Arc<Gops>,
    /// The fields shown before each GOP, in order (each once: a group without a picture is none).
    pub before: Vec<i64>,
    /// Where in the file each GOP's group header starts; empty for a program stream, which has it in packs.
    pub offsets: Vec<u64>,
    /// How many pictures there are.
    pub pictures: i64,
    /// The fields they are shown for.
    pub fields: i64,
    /// The parts of another kind than the first pictures ([`crate::other_kinds`]).
    pub(crate) others: Arc<[(f64, f64)]>,
}

impl Groups {
    /// How many fields each GOP is shown for.
    pub fn lengths(&self) -> impl Iterator<Item = i64> {
        let ends = self.before.iter().skip(1).chain([&self.fields]);
        let gops = self.before.iter().zip(ends);
        gops.map(|(start, end)| end.saturating_sub(*start))
    }

    /// Whether pictures are shown for longer than a frame (film with soft pulldown).
    #[must_use]
    pub fn has_pulldown(&self) -> bool {
        self.gops.frames > self.pictures
    }
}

/// A file as it is now: its size and time (a file is scanned again when either changes).
type Stamp = (u64, Option<SystemTime>);

/// What is known of a file's GOPs.
enum Entry {
    /// Being scanned (the flag is set and the condition told when the scan is done).
    Scanning(Stamp, Arc<(Mutex<bool>, Condvar)>),
    /// Scanned: its GOPs, or `None` for a file that is not an MPEG-2 video stream.
    Done(Stamp, Option<Arc<Groups>>),
}

static FILES: Mutex<Option<HashMap<PathBuf, Entry>>> = Mutex::new(None);

/// The name the GOPs are remembered under on disk ([`crate::store_blob`]).
const BLOB: &str = "groups1";

/// What the file's stamp is now; `None` for a file that cannot be read.
fn stamp_of(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.len(), metadata.modified().ok()))
}

/// What to do for `path` at `stamp`: the answer, a scan to wait for, or a scan to make (marked as being made).
enum Next {
    Answer(Option<Arc<Groups>>),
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

/// The GOPs of the MPEG-2 video at `path` (an elementary stream, or the video of a program stream), or `None` when the file
/// is neither, or cannot be read: known, waited for (when the file is being read ahead), or read here. A file is read once
/// for every asker of the process, and again when it changes.
#[must_use]
pub fn groups(path: &Path) -> Option<Arc<Groups>> {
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
pub fn read_groups_ahead(path: &Path) {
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
fn scan_and_note(path: &Path, stamp: Stamp, done: &(Mutex<bool>, Condvar)) -> Option<Arc<Groups>> {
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
fn remembered_or_scanned(path: &Path) -> Option<Groups> {
    let mut file = File::open(path).ok()?;
    let kind = Kind::of(&mut file)?;
    if let Some(blob) = crate::cached_blob(BLOB, path)
        && let Some(remembered) = decode(&blob)
    {
        return remembered;
    }
    let groups = match kind {
        Kind::Program => scan_program_stream(file),
        Kind::Elementary => scan(file),
    };
    crate::store_blob(BLOB, path, &encode(groups.as_ref()));
    groups
}

/// The bytes GOPs are remembered as: `none`, or numbers of 64 bits (little endian): the fields, the pictures, how long a
/// frame is, how many GOPs, offsets and parts of another kind there are, and those.
fn encode(groups: Option<&Groups>) -> Vec<u8> {
    let Some(groups) = groups else {
        return b"none".to_vec();
    };
    let count = |count: usize| i64::try_from(count).unwrap_or(i64::MAX);
    let head = [
        groups.fields,
        groups.pictures,
        groups.gops.frame,
        count(groups.before.len()),
        count(groups.offsets.len()),
        count(groups.others.len()),
    ];
    let mut bytes = Vec::with_capacity(
        8 * (head.len() + groups.before.len() + groups.offsets.len() + 2 * groups.others.len()),
    );
    let mut put = |number: [u8; 8]| bytes.extend_from_slice(&number);
    head.iter()
        .chain(&groups.before)
        .for_each(|number| put(number.to_le_bytes()));
    groups.offsets.iter().for_each(|at| put(at.to_le_bytes()));
    for (from, to) in groups.others.iter() {
        put(from.to_le_bytes());
        put(to.to_le_bytes());
    }
    bytes
}

/// [`encode`] read back: `Some(None)` for a file found not to be a stream, `None` for bytes that are not a record.
/// (M6.672: a record changed on disk with a start before 0 put a chapter there.)
fn decode(bytes: &[u8]) -> Option<Option<Groups>> {
    if bytes == b"none" {
        return Some(None);
    }
    let (numbers, rest) = bytes.as_chunks::<8>();
    let (head, numbers) = numbers.split_first_chunk::<6>()?;
    let [fields, pictures, frame, starts, offsets, parts] = head.map(i64::from_le_bytes);
    let count =
        |count: i64, most: usize| usize::try_from(count).ok().filter(|count| *count <= most);
    let starts = count(starts, MAX_GOPS).filter(|starts| *starts > 0)?;
    let offsets = count(offsets, MAX_GOPS).filter(|offsets| *offsets == 0 || *offsets == starts)?;
    let parts = count(parts, MAX_PARTS)?;
    if !rest.is_empty() || numbers.len() != starts + offsets + 2 * parts {
        return None;
    }
    let (before, numbers) = numbers.split_at_checked(starts)?;
    let (offsets, parts) = numbers.split_at_checked(offsets)?;
    let before: Vec<i64> = before
        .iter()
        .map(|number| i64::from_le_bytes(*number))
        .collect();
    let offsets: Vec<u64> = offsets.iter().map(|at| u64::from_le_bytes(*at)).collect();
    let (parts, _) = parts.as_chunks::<2>();
    let parts = parts.iter().map(|part| part.map(f64::from_le_bytes));
    let others: Vec<(f64, f64)> = parts.map(|[from, to]| (from, to)).collect();
    // In order within the stream, as a scan gives them, from field 0 on.
    let whole = fields >= 0
        && pictures >= 0
        // A second at most: no stream's frame is as long.
        && (0..=27_000_000).contains(&frame)
        && before.windows(2).all(|pair| pair.first() < pair.get(1))
        && offsets.windows(2).all(|pair| pair.first() < pair.get(1))
        && before.first().is_some_and(|first| *first >= 0)
        && before.last().is_some_and(|last| *last <= fields)
        && others.iter().all(|(from, to)| *from >= 0.0 && from < to);
    whole.then(|| Some(made(before, offsets, (fields, pictures, frame), others)))
}

/// The groups of these numbers.
fn made(
    before: Vec<i64>,
    offsets: Vec<u64>,
    (fields, pictures, frame): (i64, i64, i64),
    others: Vec<(f64, f64)>,
) -> Groups {
    // (As the stream's counter counts them: half a frame is one.)
    let frames = |fields: i64| fields / 2 + fields % 2;
    let mut starts: Vec<i64> = before.iter().map(|before| frames(*before)).collect();
    starts.dedup();
    Groups {
        gops: Arc::new(Gops {
            starts,
            frames: frames(fields),
            frame,
        }),
        before,
        offsets,
        pictures,
        fields,
        others: Arc::from(others),
    }
}

/// Follows an MPEG-2 video elementary stream as its bytes come, noting where its GOPs start.
struct Scanner {
    before: Vec<i64>,
    offsets: Vec<u64>,
    pictures: i64,
    position: u64,
    /// Finds the start codes, across the borders of what is fed, and counts the fields.
    counter: FrameCounter,
    changes: Changes,
    first_code: bool,
    /// The stream is not one whose GOPs can be told (it does not begin with a sequence header, or has too many).
    failed: bool,
}

impl Scanner {
    fn new() -> Self {
        Self {
            before: Vec::new(),
            offsets: Vec::new(),
            pictures: 0,
            position: 0,
            counter: FrameCounter::default(),
            changes: Changes::default(),
            first_code: true,
            failed: false,
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        if self.failed {
            return;
        }
        for &byte in bytes {
            let code = self.counter.feed(byte);
            self.changes.see(byte, code, &self.counter);
            self.position = self.position.saturating_add(1);
            let Some(code) = code else {
                continue;
            };
            if self.first_code && code != 0xB3 {
                self.failed = true;
                return;
            }
            self.first_code = false;
            match code {
                0x00 => self.pictures = self.pictures.saturating_add(1),
                0xB8 => self.group(),
                _ => {}
            }
        }
    }

    /// A group header's start code has ended.
    fn group(&mut self) {
        let before = self.fields();
        let offset = self.position.saturating_sub(4);
        if self.before.last() == Some(&before) {
            // (A group without a picture is none: the starts are in order, each once.)
            if let Some(last) = self.offsets.last_mut() {
                *last = offset;
            }
        } else if self.before.len() >= MAX_GOPS {
            self.failed = true;
        } else {
            self.before.push(before);
            self.offsets.push(offset);
        }
    }

    /// The fields the pictures so far are shown for.
    fn fields(&self) -> i64 {
        i64::try_from(self.counter.fields()).unwrap_or(i64::MAX)
    }

    fn finish(self, packed: bool) -> Option<Groups> {
        if self.failed || self.before.is_empty() {
            return None;
        }
        let frame = self.counter.frame_duration().unwrap_or(0);
        let counts = (self.fields(), self.pictures, frame);
        let offsets = if packed { Vec::new() } else { self.offsets };
        Some(made(self.before, offsets, counts, self.changes.parts()))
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

/// Scans an MPEG-2 video elementary stream for its GOPs. `None` unless the input begins with a sequence header and has at
/// least one GOP.
fn scan(mut input: impl Read) -> Option<Groups> {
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
    scanner.finish(false)
}

/// Scans the video of an MPEG-2 program stream (a `.mpg` / `.vob`, which goes on a disc as it is when it fits:
/// M12.6) for its GOPs, the same way.
fn scan_program_stream(input: impl Read) -> Option<Groups> {
    let mut scanner = Scanner::new();
    let mut input = std::io::BufReader::with_capacity(CHUNK, input);
    disccraft_psmux::demux::demux(&mut input, Some(&mut scanner), None, None).ok()?;
    scanner.finish(true)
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

/// Whether the file at `path` is an MPEG-2 (or MPEG-1) video elementary stream, by its first bytes.
pub(crate) fn is_elementary(path: &Path) -> bool {
    File::open(path)
        .ok()
        .and_then(|mut file| Kind::of(&mut file))
        == Some(Kind::Elementary)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{Gops, Groups, Kind, decode, encode, groups, made, read_groups_ahead, scan};
    use std::sync::Arc;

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
            gops.as_ref().map(|groups| groups.gops.starts.clone()),
            Some(vec![0, 10, 22])
        );
        let gops = gops.unwrap();
        assert_eq!((gops.gops.frames, gops.gops.frame), (34, 0));
        assert_eq!((gops.pictures, gops.fields), (34, 68));
        assert_eq!(gops.lengths().collect::<Vec<_>>(), [20, 24, 24]);
        // Where the group headers are: behind the sequence header of 7 bytes, 13 bytes a picture.
        assert_eq!(gops.offsets, [7, 7 + 6 + 130, 7 + 12 + 130 + 156]);
        assert!(!gops.has_pulldown());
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
        let film = scan(film.as_slice()).unwrap();
        assert!(film.has_pulldown());
        assert_eq!((film.pictures, film.fields), (24, 60));
        assert_eq!(film.lengths().collect::<Vec<_>>(), [30, 30]);
        let gops = film.gops;
        assert_eq!(
            *gops,
            Gops {
                starts: vec![0, 15],
                frames: 30,
                frame: 900_900,
            }
        );
        assert!(Arc::ptr_eq(&gops, &gops.counted_in(900_900)));
        // 59.94 frames a second on a timeline of 29.97, and 25 on one of 29.97.
        let of = |frame: i64| {
            Arc::new(Gops {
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
        let alone = scan(video.as_slice()).unwrap();
        let found = super::scan_program_stream(packed.as_slice()).unwrap();
        assert_eq!(
            found,
            Groups {
                offsets: Vec::new(),
                ..alone
            }
        );
    }

    /// M6.668: the bytes GOPs are remembered as on disk read back as they were; anything else is not taken.
    #[test]
    fn remembered_groups_read_back() {
        let others = vec![(1.5, 2.0), (3.0, f64::INFINITY)];
        for (before, offsets, others) in [
            (vec![0, 20, 44], vec![12, 5_000, 1 << 40], others),
            (vec![0, 37], Vec::new(), Vec::new()),
        ] {
            let groups = made(before, offsets, (68, 30, 900_900), others);
            assert_eq!(decode(&encode(Some(&groups))), Some(Some(groups)));
        }
        assert_eq!(decode(&encode(None)), Some(None));
        assert_eq!(decode(b"nonsense"), None);
        assert_eq!(decode(&[0_u8; 12]), None);
        assert_eq!(decode(b"none\0"), None);
        assert_eq!(decode(&[]), None);
    }

    /// M6.672: a record changed on disk is refused or read as a sane one, whatever its bytes: starts from 0, in
    /// order, within the stream; a record of more GOPs than are kept is refused before it is read.
    #[test]
    fn hostile_records_are_refused_or_sane() {
        let record = |numbers: &[i64]| -> Vec<u8> {
            numbers
                .iter()
                .flat_map(|number| number.to_le_bytes())
                .collect()
        };
        // The fields, the pictures, a frame's length, how many starts, offsets and parts; the starts and so on.
        let one = f64::to_bits(1.0).cast_signed();
        for good in [
            &[10, 5, 900_900, 2, 0, 0, 0, 4][..],
            &[10, 5, 0, 2, 2, 0, 0, 4, 7, 90],
            &[10, 5, 0, 1, 0, 1, 0, 0, one],
            &[i64::MAX, i64::MAX, 1, 2, 0, 0, 0, i64::MAX],
        ] {
            assert!(matches!(decode(&record(good)), Some(Some(_))), "{good:?}");
        }
        for bad in [
            &[10, 5, 0, 2, 0, 0, 4, 0][..],
            &[10, 5, 0, 2, 0, 0, 4, 4],
            &[10, 5, 0, 1, 0, 0, -3],
            &[10, 5, 0, 1, 0, 0, i64::MIN],
            &[10, 5, 0, 1, 0, 0, 11],
            &[-1, 5, 0, 1, 0, 0, 0],
            &[10, -5, 0, 1, 0, 0, 0],
            &[10, 5, -1, 1, 0, 0, 0],
            &[10, 5, i64::MAX, 1, 0, 0, 0],
            // Fewer numbers than it says, more, and none.
            &[10, 5, 0, 2, 0, 0, 0],
            &[10, 5, 0, 1, 0, 0, 0, 4],
            &[10, 5, 0, 0, 0, 0],
            &[10, 5, 0, -1, 0, 0],
            &[10, 5, 0, i64::MAX, i64::MAX, i64::MAX, 0],
            // Offsets out of order, and fewer than GOPs.
            &[10, 5, 0, 2, 2, 0, 0, 4, 90, 7],
            &[10, 5, 0, 2, 1, 0, 0, 4, 7],
            // A part that ends where it begins, and one that begins before the stream.
            &[10, 5, 0, 1, 0, 1, 0, one, one],
            &[10, 5, 0, 1, 0, 1, 0, f64::to_bits(-1.0).cast_signed(), one],
            &[
                10,
                5,
                0,
                1,
                0,
                1,
                0,
                f64::to_bits(f64::NAN).cast_signed(),
                one,
            ],
        ] {
            assert_eq!(decode(&record(bad)), None, "{bad:?}");
        }
        let starts = i64::try_from(super::MAX_GOPS + 1).unwrap();
        let mut long = record(&[i64::MAX, 5, 0, starts, 0, 0]);
        long.extend((0..starts).flat_map(i64::to_le_bytes));
        assert_eq!(decode(&long), None);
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
                    .flat_map(|_| i64::try_from(next() % 8).unwrap().to_le_bytes())
                    .collect();
            }
            if let Some(Some(groups)) = decode(&bytes) {
                assert!(groups.fields >= 0 && groups.gops.frames <= groups.fields);
                assert!(groups.before.first().is_some_and(|first| *first >= 0));
                assert!(groups.lengths().all(|length| length >= 0));
                assert!(
                    groups
                        .before
                        .last()
                        .is_some_and(|last| *last <= groups.fields)
                );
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
                let found = groups(&path).map(|groups| groups.gops.starts.clone());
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
        let first = groups(&path).unwrap();
        assert_eq!(first.gops.starts, vec![0, 3, 5]);
        // The same answer, the same allocation: not scanned again.
        assert!(Arc::ptr_eq(&first, &groups(&path).unwrap()));
        std::fs::write(&path, stream(&[2, 2])).unwrap();
        assert_eq!(groups(&path).map(|groups| groups.gops.frames), Some(4));
    }

    /// M6.668: GOPs read ahead ([`read_groups_ahead`]) answer the asks that come after, without the file being read on the
    /// asking thread (here: its bytes are replaced, its size and time kept, and the answer is still the one read
    /// ahead).
    #[test]
    fn gops_read_ahead_answer_without_reading_the_file() {
        let dir = disccraft_test_support::TempDir::new("gops-ahead").unwrap();
        let path = dir.path().join("long.m2v");
        let bytes = stream(&[12, 12, 12, 12]);
        std::fs::write(&path, &bytes).unwrap();
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        read_groups_ahead(&path);
        // Waits for the scan ahead (or makes it, when it has not started).
        let ahead = groups(&path).unwrap();
        // Same size and time, other bytes: a scan now would find no stream.
        std::fs::write(&path, vec![0xFF_u8; bytes.len()]).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(modified).unwrap();
        drop(file);
        assert!(Arc::ptr_eq(&ahead, &groups(&path).unwrap()));
        assert_eq!(ahead.gops.starts, vec![0, 12, 24, 36]);
    }
}
