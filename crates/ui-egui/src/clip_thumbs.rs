//! The pictures along a video clip in the Timeline viewer (M6.483). Encore shows, under a clip's name, the frame at
//! the clip's head and at every chapter point in it, each from its place to the next. The frames are decoded on a
//! thread of their own (the newest asked first, so what is on screen comes before what was scrolled past) and kept
//! as textures for the session, and on disk with the file's other facts for the next run. The thread decodes with a
//! decoder of its own and waits while the monitor plays (or the disc preview is open): decoding the pictures with
//! the monitor's shared decoder, beside playback, made the monitor stutter for the first minute after a project was
//! opened (M6.486).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

/// A picture: the asset and the frame number in its file.
pub(crate) type ThumbKey = (u64, i64);

/// The size the pictures are decoded at (16:9; a 4:3 picture comes with bars at the sides).
const THUMB_SIZE: (u32, u32) = (128, 72);
/// How many files the thread keeps open (the decoders are kept for the next picture of the same file).
const OPEN_FILES: usize = 3;
/// How many pictures are kept before the least lately drawn ones are forgotten (M6.670: one at a time, the ones on
/// screen never: it was all of them at once, so with more than this many on screen each came back, was decoded
/// again and pushed the others out, over and over).
const KEPT: usize = 800;

/// A picture asked for.
struct Job {
    key: ThumbKey,
    path: PathBuf,
    seconds: f64,
    /// Where in the file the picture's stretch ends: a black frame is passed over for the first lit one before it.
    until: f64,
}

/// The decoded picture (RGB) or `None` when the frame could not be read.
type Decoded = Option<(u32, u32, Vec<u8>)>;

#[derive(Default)]
struct Shared {
    /// Pictures waiting to be decoded (the newest at the back, taken first).
    jobs: VecDeque<Job>,
    /// Pictures decoded and not yet made textures.
    done: Vec<(ThumbKey, Decoded)>,
    /// The thread was stopped.
    closed: bool,
    /// The thread waits (playback needs the computer).
    paused: bool,
}

/// The pictures decoded so far and the thread that decodes them.
pub(crate) struct ClipThumbs {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    /// Textures by picture; `None` for a frame that could not be read.
    textures: HashMap<ThumbKey, Option<egui::TextureHandle>>,
    /// The pass each picture was last drawn (asked for) on: the least lately drawn go first.
    drawn: HashMap<ThumbKey, u64>,
    /// Pictures asked for and not yet back.
    asked: HashSet<ThumbKey>,
    /// The thread has been started.
    started: bool,
    /// What [`ClipThumbs::set_paused`] last said.
    paused: bool,
}

impl Default for ClipThumbs {
    fn default() -> Self {
        Self {
            shared: Arc::new((Mutex::new(Shared::default()), Condvar::new())),
            textures: HashMap::new(),
            drawn: HashMap::new(),
            asked: HashSet::new(),
            started: false,
            paused: false,
        }
    }
}

impl Drop for ClipThumbs {
    fn drop(&mut self) {
        if let Ok(mut shared) = self.shared.0.lock() {
            shared.closed = true;
            shared.jobs.clear();
        }
        self.shared.1.notify_all();
    }
}

impl ClipThumbs {
    /// The picture `key` (the frame at `seconds` in the file `path`, or the first lit one after it before `until`
    /// when it is black, as Encore finds bright pictures for the timeline) when it is ready; otherwise asks for it
    /// (once) and the viewer is drawn again when it comes.
    pub(crate) fn get(
        &mut self,
        ctx: &egui::Context,
        key: ThumbKey,
        path: &std::path::Path,
        (seconds, until): (f64, f64),
    ) -> Option<egui::TextureHandle> {
        let _ = self.drawn.insert(key, ctx.cumulative_pass_nr());
        self.collect(ctx);
        if let Some(texture) = self.textures.get(&key) {
            return texture.clone();
        }
        if self.asked.insert(key) {
            self.start(ctx);
            if let Ok(mut shared) = self.shared.0.lock() {
                shared.jobs.push_back(Job {
                    key,
                    path: path.to_path_buf(),
                    seconds: if seconds.is_finite() {
                        seconds.max(0.0)
                    } else {
                        0.0
                    },
                    until: if until.is_finite() { until } else { 0.0 },
                });
            }
            self.shared.1.notify_one();
        }
        None
    }

    /// Holds the thread while `paused` (the monitor is playing or the disc preview is open); a picture half
    /// looked for is put back and done afterwards.
    pub(crate) fn set_paused(&mut self, paused: bool) {
        if paused == self.paused {
            return;
        }
        self.paused = paused;
        if let Ok(mut shared) = self.shared.0.lock() {
            shared.paused = paused;
        }
        self.shared.1.notify_all();
    }

    /// Forgets every picture (a project closed). One still being decoded is for the project before: its thread ends
    /// with it (M6.969).
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Forgets the pictures of asset `asset` (its file is another one now, or was edited); the others asked for are
    /// asked for again.
    pub(crate) fn forget(&mut self, asset: u64) {
        if !self.drawn.keys().any(|(of, _)| *of == asset) {
            return;
        }
        let mut textures = std::mem::take(&mut self.textures);
        let mut drawn = std::mem::take(&mut self.drawn);
        textures.retain(|(of, _), _| *of != asset);
        drawn.retain(|(of, _), _| *of != asset);
        self.clear();
        self.textures = textures;
        self.drawn = drawn;
    }

    /// Makes textures of the pictures that came back, forgetting the least lately drawn ones past [`KEPT`].
    fn collect(&mut self, ctx: &egui::Context) {
        let done = match self.shared.0.lock() {
            Ok(mut shared) => std::mem::take(&mut shared.done),
            Err(_) => return,
        };
        if done.is_empty() {
            return;
        }
        self.forget_least_drawn(done.len(), ctx.cumulative_pass_nr());
        for (key, picture) in done {
            let _ = self.asked.remove(&key);
            let texture = picture.and_then(|(width, height, rgb)| {
                let size = [usize::try_from(width).ok()?, usize::try_from(height).ok()?];
                (rgb.len() == size[0].checked_mul(size[1])?.checked_mul(3)?).then(|| {
                    ctx.load_texture(
                        format!("clip_thumb_{}_{}", key.0, key.1),
                        egui::ColorImage::from_rgb(size, &rgb),
                        egui::TextureOptions::LINEAR,
                    )
                })
            });
            let _ = self.textures.insert(key, texture);
        }
    }

    /// Makes room for `coming` more pictures: the least lately drawn go until [`KEPT`] are left, but none drawn on
    /// this pass or the one before (what is on screen stays, even when more than [`KEPT`] are).
    fn forget_least_drawn(&mut self, coming: usize, pass: u64) {
        let over = (self.textures.len() + coming).saturating_sub(KEPT);
        if over == 0 {
            return;
        }
        let mut old: Vec<(u64, ThumbKey)> = self
            .textures
            .keys()
            .map(|key| (self.drawn.get(key).copied().unwrap_or(0), *key))
            .filter(|(drawn, _)| drawn.saturating_add(1) < pass)
            .collect();
        old.sort_unstable();
        for (_, key) in old.into_iter().take(over) {
            let _ = self.textures.remove(&key);
            let _ = self.drawn.remove(&key);
        }
    }

    /// Starts the thread the first time a picture is asked for.
    fn start(&mut self, ctx: &egui::Context) {
        if self.started {
            return;
        }
        self.started = true;
        let (shared, ctx) = (Arc::clone(&self.shared), ctx.clone());
        let spawned = std::thread::Builder::new()
            .name("disccraft-clip-thumbs".to_owned())
            .spawn(move || decode_thumbs(&shared, &ctx));
        if spawned.is_err()
            && let Ok(mut shared) = self.shared.0.lock()
        {
            shared.closed = true;
        }
    }
}

/// The thread: decodes the newest picture asked for, keeping a few files open.
fn decode_thumbs(shared: &(Mutex<Shared>, Condvar), ctx: &egui::Context) {
    let mut open: Vec<disccraft_engine::FrameSource> = Vec::new();
    loop {
        let job = {
            let Ok(mut state) = shared.0.lock() else {
                return;
            };
            loop {
                if state.closed {
                    return;
                }
                if !state.paused
                    && let Some(job) = state.jobs.pop_back()
                {
                    break job;
                }
                state = match shared.1.wait(state) {
                    Ok(state) => state,
                    Err(_) => return,
                };
            }
        };
        // Asked before each frame is decoded: playback has started, or the app is closing.
        let go_on = || {
            shared
                .0
                .lock()
                .map(|state| !state.paused && !state.closed)
                .unwrap_or(false)
        };
        // A panic in a decoder must not take the app down: the picture is just missing.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            decode_one(&mut open, &job, &go_on)
        }))
        .unwrap_or(Outcome::Done(None));
        if let Ok(mut state) = shared.0.lock() {
            match outcome {
                Outcome::Done(picture) => state.done.push((job.key, picture)),
                // Back at the front of the line, for when playback stops.
                Outcome::Stopped => state.jobs.push_back(job),
            }
        }
        ctx.request_repaint();
    }
}

/// How a picture came out.
enum Outcome {
    /// Decoded (or not readable: `None`).
    Done(Decoded),
    /// Left for later: the thread was paused while it looked.
    Stopped,
}

/// One picture: remembered from an earlier run, or decoded with a decoder of the thread's own (not the one the
/// monitor plays with: a picture far away in the same file moved it, a stutter each time), kept open for the next
/// picture of the file, and then remembered (M6.486).
fn decode_one(
    open: &mut Vec<disccraft_engine::FrameSource>,
    job: &Job,
    go_on: &dyn Fn() -> bool,
) -> Outcome {
    if let Some(frame) =
        disccraft_engine::remembered_timeline_picture(&job.path, job.seconds, job.until, THUMB_SIZE)
    {
        return Outcome::Done(Some((frame.width, frame.height, frame.rgb)));
    }
    if !go_on() {
        return Outcome::Stopped;
    }
    let index = match open.iter().position(|source| source.path() == job.path) {
        Some(index) => index,
        None => {
            let Ok(source) = disccraft_engine::FrameSource::open_own(&job.path) else {
                return Outcome::Done(None);
            };
            if open.len() >= OPEN_FILES {
                let _ = open.remove(0);
            }
            open.push(source);
            open.len() - 1
        }
    };
    let Some(source) = open.get(index) else {
        return Outcome::Done(None);
    };
    match source.lit_frame(job.seconds, THUMB_SIZE, job.until, go_on) {
        Ok(Some(frame)) => {
            disccraft_engine::remember_timeline_picture(
                &job.path,
                (job.seconds, job.until),
                THUMB_SIZE,
                &frame,
            );
            Outcome::Done(Some((frame.width, frame.height, frame.rgb)))
        }
        Ok(None) => Outcome::Stopped,
        Err(_) => Outcome::Done(None),
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::{ClipThumbs, KEPT, ThumbKey};

    /// M6.670: past [`KEPT`] pictures, the least lately drawn go one by one and the ones on screen stay (it was all
    /// of them at once, the ones on screen too, so they were decoded again and again).
    #[test]
    fn the_least_lately_drawn_pictures_go_first() {
        let ctx = egui::Context::default();
        let mut thumbs = ClipThumbs::default();
        let path = std::path::Path::new("never-opened.mp4");
        let key = |n: usize| -> ThumbKey { (1, i64::try_from(n).unwrap()) };
        for n in 0..KEPT {
            let _ = thumbs.textures.insert(key(n), None);
            let _ = thumbs.drawn.insert(key(n), 0);
        }
        for _ in 0..4 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
            output.textures_delta.clear();
        }
        // Ten of them are on screen now.
        let on_screen: Vec<ThumbKey> = (0..10).map(|n| key(n * 50)).collect();
        for shown in &on_screen {
            assert!(thumbs.get(&ctx, *shown, path, (0.0, 0.0)).is_none());
        }
        // Five more come back from the thread.
        {
            let mut shared = thumbs.shared.0.lock().unwrap();
            for n in 0..5 {
                shared.done.push((key(KEPT + n), None));
            }
        }
        let _ = thumbs.get(&ctx, on_screen[0], path, (0.0, 0.0));
        assert_eq!(thumbs.textures.len(), KEPT);
        for shown in &on_screen {
            assert!(
                thumbs.textures.contains_key(shown),
                "{shown:?} was on screen"
            );
        }
        for n in 0..5 {
            assert!(thumbs.textures.contains_key(&key(KEPT + n)));
        }
        // More on screen than are kept: none of them goes (memory follows what is shown).
        let now = ctx.cumulative_pass_nr();
        let kept: Vec<ThumbKey> = thumbs.textures.keys().copied().collect();
        for shown in kept {
            let _ = thumbs.drawn.insert(shown, now);
        }
        {
            let mut shared = thumbs.shared.0.lock().unwrap();
            shared.done.push((key(2 * KEPT), None));
        }
        let _ = thumbs.get(&ctx, on_screen[1], path, (0.0, 0.0));
        assert!(thumbs.textures.len() > KEPT);
        assert!(
            on_screen
                .iter()
                .all(|shown| thumbs.textures.contains_key(shown))
        );
    }
}
