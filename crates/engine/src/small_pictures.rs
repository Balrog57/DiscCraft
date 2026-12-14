//! The small pictures of the project's stills (M6.1046): the Project panel's and the slideshow's thumbnails, and a slide
//! as the preview shows it.
//!
//! Each was made of the whole picture, read again every time, on the window's own thread or, for every photo of an
//! import at once, on a thread each: two hundred camera photos asked for a hundred gigabytes. Here they are made on
//! [`MOST_MAKERS`] threads, one photo at a time each, of a photo made smaller while it is read
//! ([`disccraft_photo::small_picture`]). The last ones are kept in memory, and the thumbnails between runs too, beside the
//! videos' (`disccraft_transcode::cached_blob`).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

/// The most threads that make small pictures at once.
const MOST_MAKERS: usize = 2;
/// The most bytes of small pictures kept in memory.
const MOST_BYTES: usize = 64 << 20;
/// The name stills' thumbnails are remembered under between runs.
const BLOB: &str = "still1";

/// A small picture, RGB24.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Small {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgb: Vec<u8>,
}

/// Which small picture of which file (as it is now).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    path: PathBuf,
    length: u64,
    modified: Option<SystemTime>,
    edge: u32,
    over_black: bool,
    remembered: bool,
}

/// A small picture, or why there is none.
type Made = Arc<Result<Small, String>>;

#[derive(Default)]
struct State {
    /// The lately made, the last one last.
    made: VecDeque<(Key, Made)>,
    waiting: VecDeque<Key>,
    making: Vec<Key>,
    makers: usize,
}

static STATE: Mutex<State> = Mutex::new(State {
    made: VecDeque::new(),
    waiting: VecDeque::new(),
    making: Vec::new(),
    makers: 0,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

impl State {
    fn made(&mut self, key: &Key) -> Option<Made> {
        let at = self.made.iter().position(|(other, _)| other == key)?;
        let found = self.made.remove(at)?;
        let made = Arc::clone(&found.1);
        self.made.push_back(found);
        Some(made)
    }

    fn keep(&mut self, key: Key, made: &Made) {
        self.made.retain(|(other, _)| *other != key);
        self.made.push_back((key, Arc::clone(made)));
        let bytes = |made: &Made| made.as_ref().as_ref().map_or(0, |small| small.rgb.len());
        let mut kept: usize = self.made.iter().map(|(_, made)| bytes(made)).sum();
        // (The last one always stays: it is what is asked for.)
        while kept > MOST_BYTES && self.made.len() > 1 {
            if let Some((_, gone)) = self.made.pop_front() {
                kept = kept.saturating_sub(bytes(&gone));
            }
        }
    }
}

/// The picture of the still at `path` at most `edge` pixels each way, over black (`over_black`) or with its transparent
/// parts as their colours are, remembered between runs (`remembered`). With `wait` it is made now, else on a thread of its
/// own: `None` until it is ready.
pub(crate) fn get(
    path: &Path,
    (edge, over_black, remembered): (u32, bool, bool),
    wait: bool,
) -> Option<Made> {
    let metadata = std::fs::metadata(path).ok();
    let key = Key {
        path: path.to_path_buf(),
        length: metadata.as_ref().map_or(0, std::fs::Metadata::len),
        modified: metadata.and_then(|metadata| metadata.modified().ok()),
        edge,
        over_black,
        remembered,
    };
    {
        let mut state = state();
        if let Some(made) = state.made(&key) {
            return Some(made);
        }
        if !wait {
            if !state.waiting.contains(&key) && !state.making.contains(&key) {
                state.waiting.push_back(key);
            }
            if state.makers < MOST_MAKERS && !state.waiting.is_empty() {
                state.makers = state.makers.saturating_add(1);
                drop(state);
                let maker = std::thread::Builder::new()
                    .name("disccraft-small-pictures".to_owned())
                    .spawn(make_all);
                if maker.is_err() {
                    let mut state = self::state();
                    state.makers = state.makers.saturating_sub(1);
                }
            }
            return None;
        }
    }
    let made = Arc::new(make(&key));
    state().keep(key, &made);
    Some(made)
}

/// Whether a small picture of the still at `path` is being made, or waits to be.
pub(crate) fn making(path: &Path) -> bool {
    let state = state();
    let mut keys = state.waiting.iter().chain(&state.making);
    keys.any(|key| key.path == path)
}

/// Makes the pictures that wait, one after another, until none does.
fn make_all() {
    loop {
        let key = {
            let mut state = state();
            let Some(key) = state.waiting.pop_front() else {
                state.makers = state.makers.saturating_sub(1);
                return;
            };
            state.making.push(key.clone());
            key
        };
        let turn = disccraft_photo::Turn::to_read(&key.path);
        let made = std::panic::catch_unwind(|| make(&key))
            .unwrap_or_else(|_| Err("the picture cannot be read".to_owned()));
        drop(turn);
        let made = Arc::new(made);
        let mut state = state();
        state.making.retain(|other| *other != key);
        state.keep(key, &made);
    }
}

fn make(key: &Key) -> Result<Small, String> {
    let path = key.path.as_path();
    if key.remembered
        && let Some(small) = disccraft_transcode::cached_blob(BLOB, path).and_then(|b| read(&b))
    {
        return Ok(small);
    }
    let picture = disccraft_photo::small_picture(path, key.edge).map_err(|e| e.to_string())?;
    let rgb = picture.rgba.as_chunks::<4>().0.iter();
    let small = Small {
        width: picture.width,
        height: picture.height,
        rgb: if key.over_black {
            rgb.flat_map(|&[r, g, b, a]| [r, g, b].map(|colour| shown_over_black(colour, a)))
                .collect()
        } else {
            rgb.flat_map(|&[r, g, b, _]| [r, g, b]).collect()
        },
    };
    if key.remembered {
        disccraft_transcode::store_blob(BLOB, path, &blob(&small));
    }
    Ok(small)
}

/// `colour` with `alpha` over black.
fn shown_over_black(colour: u8, alpha: u8) -> u8 {
    u8::try_from((u16::from(colour) * u16::from(alpha) + 127) / 255).unwrap_or(u8::MAX)
}

/// `small` as it is remembered: its width, its height, its pixels.
fn blob(small: &Small) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(small.rgb.len().saturating_add(8));
    bytes.extend_from_slice(&small.width.to_le_bytes());
    bytes.extend_from_slice(&small.height.to_le_bytes());
    bytes.extend_from_slice(&small.rgb);
    bytes
}

fn read(bytes: &[u8]) -> Option<Small> {
    let (width, rest) = bytes.split_first_chunk::<4>()?;
    let (height, rgb) = rest.split_first_chunk::<4>()?;
    let (width, height) = (u32::from_le_bytes(*width), u32::from_le_bytes(*height));
    let expected = u64::from(width)
        .checked_mul(u64::from(height))?
        .checked_mul(3)?;
    (width > 0 && height > 0 && u64::try_from(rgb.len()).ok()? == expected).then(|| Small {
        width,
        height,
        rgb: rgb.to_vec(),
    })
}
