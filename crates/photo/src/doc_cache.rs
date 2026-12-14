//! M6.693: the layered documents (PSD, PSB, PhotoCraft) and pictures PhotoCraft has read, kept while their files stay
//! as they were.
//!
//! PhotoCraft's reader starts some 30 threads for each file it reads (photocraft#19880): 13 ms on a quiet machine, but
//! seconds on a busy one, and DiscCraft asks for the same menu PSD again and again (its pictures, its buttons, its
//! layers, its pages, the check, the build). Each file is read once for as long as its size and modification time
//! stay the same (Edit in PhotoCraft writes it, and the next ask reads it again); what was read is shared, not copied,
//! by every caller on every thread, and one read serves the callers that ask for a file while it is being read.
//! What is kept is bounded by an estimate of the read documents' pixels (the least lately used go first). M6.775: what
//! needs more documents at once than are kept (a menu of many PSDs) would have them let each other go for ever while it
//! does not wait for their reads; one let go again and again is waited for ([`keeps_going`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use photocraft_doc::{Document, Layer, LayerContent};
use photocraft_geom::Rect;

use crate::PhotoError;

/// A document as read: the document and its canvas, and the size of the picture it was made of.
pub(crate) struct Loaded {
    pub(crate) doc: Document,
    pub(crate) canvas: Rect,
    /// A picture's own size, where it was not read as a document (M6.1045: a large one is made smaller).
    pub(crate) size: Option<(u32, u32)>,
}

/// The most documents kept (M6.775: 16 before, fewer than a menu may have on it).
const MOST_KEPT: usize = 256;
/// The most of their estimated pixels kept, in bytes.
const MOST_BYTES: u64 = 512 * 1024 * 1024;
/// How long it is remembered that a document was let go.
const REMEMBERED: Duration = Duration::from_secs(60);

/// What a file was when it was read: its size and modification time.
type Stamp = (u64, Option<SystemTime>);
/// A file's read, once it is done (one read for the callers that wait for it).
type Slot = Arc<OnceLock<Result<Arc<Loaded>, (String, String)>>>;

struct Entry {
    stamp: Stamp,
    slot: Slot,
    /// The estimate of its pixels, once read (0 until then).
    bytes: u64,
    /// When it was last asked for (a count of asks).
    used: u64,
}

#[derive(Default)]
struct Cache {
    entries: HashMap<PathBuf, Entry>,
    asks: u64,
    /// The documents let go lately: what the file was, when the last time was, and how often.
    let_go: HashMap<PathBuf, (Stamp, Instant, u32)>,
}

impl Cache {
    /// Lets the document at `path` go.
    fn let_go(&mut self, path: &Path) {
        let Some(entry) = self.entries.remove(path) else {
            return;
        };
        self.let_go
            .retain(|_, (_, when, _)| when.elapsed() < REMEMBERED);
        let before = match self.let_go.get(path) {
            Some((stamp, _, times)) if *stamp == entry.stamp => *times,
            _ => 0,
        };
        let times = before.saturating_add(1);
        self.let_go
            .insert(path.to_path_buf(), (entry.stamp, Instant::now(), times));
    }
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Cache::default()))
}

/// The document at `path`, read with `read` unless it was read before and the file has not changed since.
pub(crate) fn load(
    path: &Path,
    read: impl FnOnce() -> Result<Loaded, PhotoError> + Send,
) -> Result<Arc<Loaded>, PhotoError> {
    let display = path.display().to_string();
    let metadata = std::fs::metadata(path).map_err(|error| PhotoError::Io {
        path: display.clone(),
        message: error.to_string(),
    })?;
    let stamp: Stamp = (metadata.len(), metadata.modified().ok());
    let key = path.to_path_buf();
    let slot = {
        let mut cache = cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.asks = cache.asks.saturating_add(1);
        let asks = cache.asks;
        match cache.entries.get_mut(&key) {
            Some(entry) if entry.stamp == stamp => {
                entry.used = asks;
                Arc::clone(&entry.slot)
            }
            _ => {
                // A file that changed is read again (its earlier read goes).
                let slot: Slot = Arc::new(OnceLock::new());
                cache.entries.insert(
                    key.clone(),
                    Entry {
                        stamp,
                        slot: Arc::clone(&slot),
                        bytes: 0,
                        used: asks,
                    },
                );
                slot
            }
        }
    };
    let result = slot.get_or_init(|| {
        let read = crate::apart::apart(read);
        read.map(Arc::new).map_err(|error| match error {
            PhotoError::Io { path, message } => (path, message),
            PhotoError::Invalid(message) => (String::new(), message),
        })
    });
    match result {
        Ok(loaded) => {
            let loaded = Arc::clone(loaded);
            let mut cache = cache()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(entry) = cache.entries.get_mut(&key)
                && Arc::ptr_eq(&entry.slot, &slot)
                && entry.bytes == 0
            {
                entry.bytes = estimate(&loaded).max(1);
            }
            trim(&mut cache, &key);
            Ok(loaded)
        }
        Err((error_path, message)) => {
            // A read that failed is not kept: the next ask tries again (the file may be being written).
            let mut cache = cache()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if cache
                .entries
                .get(&key)
                .is_some_and(|entry| Arc::ptr_eq(&entry.slot, &slot))
            {
                cache.entries.remove(&key);
            }
            Err(if error_path.is_empty() {
                PhotoError::Invalid(message.clone())
            } else {
                PhotoError::Io {
                    path: error_path.clone(),
                    message: message.clone(),
                }
            })
        }
    }
}

/// M6.694: whether the document at `path` has been read and the file is still as it was then: asking for it now
/// does not read it (nor wait for a read).
pub(crate) fn is_ready(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    let stamp: Stamp = (metadata.len(), metadata.modified().ok());
    let cache = cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache
        .entries
        .get(path)
        .is_some_and(|entry| entry.stamp == stamp && entry.slot.get().is_some_and(Result::is_ok))
}

/// M6.775: whether the document at `path` was read and let go twice and more lately, its file unchanged: reading it on
/// another thread and looking again later would go on for ever.
pub(crate) fn keeps_going(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    let stamp: Stamp = (metadata.len(), metadata.modified().ok());
    cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .let_go
        .get(path)
        .is_some_and(|(known, when, times)| {
            *known == stamp && *times >= 2 && when.elapsed() < REMEMBERED
        })
}

/// For tests: lets every read document whose path has `mark` in it go, as when others took its place.
pub(crate) fn let_go_of(mark: &str) {
    let mut cache = cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let paths: Vec<PathBuf> = cache
        .entries
        .iter()
        .filter(|(path, entry)| entry.bytes > 0 && path.to_string_lossy().contains(mark))
        .map(|(path, _)| path.clone())
        .collect();
    for path in paths {
        cache.let_go(&path);
    }
}

/// Lets the least lately used documents go (never `keep`, the one just asked for) while more are kept than allowed.
fn trim(cache: &mut Cache, keep: &Path) {
    loop {
        let bytes: u64 = cache.entries.values().map(|entry| entry.bytes).sum();
        if cache.entries.len() <= MOST_KEPT && bytes <= MOST_BYTES {
            return;
        }
        let oldest = cache
            .entries
            .iter()
            .filter(|(path, entry)| path.as_path() != keep && entry.bytes > 0)
            .min_by_key(|(_, entry)| entry.used)
            .map(|(path, _)| path.clone());
        match oldest {
            Some(path) => cache.let_go(&path),
            None => return,
        }
    }
}

/// An estimate of the memory a read document takes: four bytes a pixel of its canvas for every layer.
fn estimate(loaded: &Loaded) -> u64 {
    fn layers(list: &[Layer]) -> u64 {
        list.iter()
            .map(|layer| match &layer.content {
                LayerContent::Group(group) => 1u64.saturating_add(layers(&group.children)),
                _ => 1,
            })
            .fold(0u64, u64::saturating_add)
    }
    let width = crate::rect_width_u32(loaded.canvas).map_or(0, u64::from);
    let height = crate::rect_height_u32(loaded.canvas).map_or(0, u64::from);
    width
        .saturating_mul(height)
        .saturating_mul(4)
        .saturating_mul(layers(&loaded.doc.layers).max(1))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{Cache, Entry, MOST_BYTES, MOST_KEPT, load, trim};
    use crate::{PhotoError, PsdLayer, write_layered_psd};

    /// A small layered document at `path`: one layer of `side` x `side` red pixels on a 64 x 48 canvas.
    fn write(path: &Path, side: u32) {
        let mut rgba = vec![0_u8; 64 * 48 * 4];
        for y in 0..side.min(48) {
            for x in 0..side.min(64) {
                let at = ((y * 64 + x) * 4) as usize;
                rgba[at..at + 4].copy_from_slice(&[255, 0, 0, 255]);
            }
        }
        write_layered_psd(
            path,
            64,
            48,
            &[PsdLayer::Raster {
                name: "Red".to_owned(),
                rgba,
                visible: true,
            }],
        )
        .unwrap();
    }

    /// Reads `path` with the crate's own reader, counting the reads in `count`.
    fn counted(path: &Path, count: &AtomicUsize) -> Result<Arc<super::Loaded>, PhotoError> {
        load(path, || {
            count.fetch_add(1, Ordering::SeqCst);
            let bytes = std::fs::read(path).map_err(|error| PhotoError::Io {
                path: path.display().to_string(),
                message: error.to_string(),
            })?;
            let imported =
                photocraft_io::import("doc.psd", &bytes).map_err(|error| PhotoError::Io {
                    path: path.display().to_string(),
                    message: error.to_string(),
                })?;
            let canvas = crate::canvas_rect(&imported.document)?;
            Ok(super::Loaded {
                doc: imported.document,
                canvas,
                size: None,
            })
        })
    }

    /// An unchanged file is read once and shared; one written again (another size, another time) is read again.
    #[test]
    fn a_file_is_read_once_until_it_changes() {
        let dir = disccraft_test_support::TempDir::new("photo-doc-cache").unwrap();
        let path = dir.path().join("menu.psd");
        write(&path, 10);
        let count = AtomicUsize::new(0);
        let first = counted(&path, &count).unwrap();
        let again = counted(&path, &count).unwrap();
        assert!(Arc::ptr_eq(&first, &again));
        assert_eq!(count.load(Ordering::SeqCst), 1);
        // Written again, as Edit in PhotoCraft does: read again, and what it says now.
        std::thread::sleep(std::time::Duration::from_millis(20));
        write(&path, 40);
        let changed = counted(&path, &count).unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 2);
        assert!(!Arc::ptr_eq(&first, &changed));
        let red = |loaded: &super::Loaded| {
            crate::image_from_rgba8(crate::flatten(&loaded.doc).to_rgba8())
                .unwrap()
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| pixel[0] == 255)
                .count()
        };
        assert_eq!(red(&first), 100);
        assert_eq!(red(&changed), 40 * 40);
    }

    /// A read that fails is not kept: the next ask reads again.
    #[test]
    fn a_failed_read_is_tried_again() {
        let dir = disccraft_test_support::TempDir::new("photo-doc-cache-bad").unwrap();
        let path = dir.path().join("broken.psd");
        std::fs::write(&path, b"8BPS not really").unwrap();
        let count = AtomicUsize::new(0);
        assert!(counted(&path, &count).is_err());
        assert!(counted(&path, &count).is_err());
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    /// Many threads asking for one file at once wait for one read and share it.
    #[test]
    fn threads_asking_at_once_share_one_read() {
        let dir = disccraft_test_support::TempDir::new("photo-doc-cache-threads").unwrap();
        let path = dir.path().join("shared.psd");
        write(&path, 20);
        let count = AtomicUsize::new(0);
        let read: Vec<Arc<super::Loaded>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| counted(&path, &count).unwrap()))
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect()
        });
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(read.iter().all(|loaded| Arc::ptr_eq(loaded, &read[0])));
    }

    /// What is kept stays within its bounds, the least lately used going first, and never the one just asked for.
    #[test]
    fn the_least_lately_used_go_first() {
        let entry = |bytes: u64, used: u64| Entry {
            stamp: (0, None),
            slot: Arc::default(),
            bytes,
            used,
        };
        let mut cache = Cache::default();
        for index in 0..(MOST_KEPT as u64 + 4) {
            cache
                .entries
                .insert(format!("{index}.psd").into(), entry(1, index));
        }
        trim(&mut cache, Path::new("0.psd"));
        assert_eq!(cache.entries.len(), MOST_KEPT);
        // The oldest went, but the one just asked for (0) stayed.
        assert!(cache.entries.contains_key(Path::new("0.psd")));
        assert!(!cache.entries.contains_key(Path::new("1.psd")));
        assert!(
            cache
                .entries
                .contains_key(Path::new(&format!("{}.psd", MOST_KEPT + 3)))
        );
        // By size: two large ones over the bound leave room for the newer.
        let mut cache = Cache::default();
        cache
            .entries
            .insert("old.psd".into(), entry(MOST_BYTES / 2 + 1, 1));
        cache
            .entries
            .insert("new.psd".into(), entry(MOST_BYTES / 2 + 1, 2));
        trim(&mut cache, Path::new("new.psd"));
        assert_eq!(cache.entries.len(), 1);
        assert!(cache.entries.contains_key(Path::new("new.psd")));
    }
}
