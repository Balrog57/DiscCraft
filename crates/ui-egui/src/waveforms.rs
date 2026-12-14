//! Audio waveforms for the timeline (ROADMAP M9.10): each asset's peaks ([`disccraft_engine::waveform`]) worked out
//! once, on a thread of their own, and kept for the session; the timeline draws them as the Craft apps do
//! ([`crate::craft_timeline::draw_waveform`]).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// One asset's peaks and the largest of them.
#[derive(Clone, Debug)]
pub(crate) struct Peaks {
    pub(crate) peaks: Arc<Vec<(f32, f32)>>,
    pub(crate) max: f32,
}

/// The peaks worked out so far, and the assets being worked out.
#[derive(Default)]
pub(crate) struct Waveforms {
    done: Arc<Mutex<HashMap<u64, Peaks>>>,
    pending: Arc<Mutex<HashSet<u64>>>,
}

impl Waveforms {
    /// The peaks of asset `asset` (the file `path`) when they are ready; otherwise starts working them out (once)
    /// and asks for a repaint when they are.
    pub(crate) fn get(&self, asset: u64, path: PathBuf, ctx: &egui::Context) -> Option<Peaks> {
        if let Some(peaks) = self.done.lock().ok()?.get(&asset) {
            return Some(peaks.clone());
        }
        {
            let mut pending = self.pending.lock().ok()?;
            if !pending.insert(asset) {
                return None;
            }
        }
        let (done, pending, ctx) = (self.done.clone(), self.pending.clone(), ctx.clone());
        let spawned = std::thread::Builder::new()
            .name("disccraft-waveform".to_owned())
            .spawn(move || {
                // A panic in a decoder must not take the app down: the asset just has no waveform.
                let peaks = std::panic::catch_unwind(|| {
                    disccraft_engine::waveform::audio_peaks(&path).unwrap_or_default()
                })
                .unwrap_or_default();
                let max = peaks
                    .iter()
                    .fold(0f32, |m, (lo, hi)| m.max(lo.abs()).max(hi.abs()));
                if let Ok(mut done) = done.lock() {
                    let _ = done.insert(
                        asset,
                        Peaks {
                            peaks: Arc::new(peaks),
                            max,
                        },
                    );
                }
                if let Ok(mut pending) = pending.lock() {
                    let _ = pending.remove(&asset);
                }
                ctx.request_repaint();
            });
        if spawned.is_err()
            && let Ok(mut pending) = self.pending.lock()
        {
            let _ = pending.remove(&asset);
        }
        None
    }

    /// Forgets every waveform (a project closed). One still being worked out is for the project before: it does not
    /// come in here any more (M6.969).
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Forgets the waveform of asset `asset` (its file is another one now, or was edited).
    pub(crate) fn forget(&mut self, asset: u64) {
        let kept = |shared: &Arc<Mutex<HashMap<u64, Peaks>>>| {
            let mut kept = shared.lock().map(|done| done.clone()).unwrap_or_default();
            let _ = kept.remove(&asset);
            kept
        };
        // The threads at work go on with the ones before; what they bring is asked for again.
        *self = Self {
            done: Arc::new(Mutex::new(kept(&self.done))),
            pending: Arc::default(),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::{Peaks, Waveforms};
    use std::sync::Arc;

    /// M6.969: a waveform still being worked out when its project is closed, or its asset's file is replaced, does not
    /// become that of another file of the same number.
    #[test]
    fn a_waveform_worked_out_too_late_is_not_shown() {
        let mut waveforms = Waveforms::default();
        let finish = |waveforms: &Waveforms, asset| {
            let done = Arc::clone(&waveforms.done);
            move || {
                let peaks = Peaks {
                    peaks: Arc::default(),
                    max: 1.0,
                };
                let _ = done.lock().unwrap().insert(asset, peaks);
            }
        };
        let holds = |waveforms: &Waveforms, asset| {
            let done = waveforms.done.lock().unwrap();
            done.contains_key(&asset)
        };
        finish(&waveforms, 2)();
        let late = finish(&waveforms, 1);
        waveforms.forget(1);
        late();
        assert!(!holds(&waveforms, 1) && holds(&waveforms, 2));
        let late = finish(&waveforms, 1);
        waveforms.clear();
        late();
        assert!(!holds(&waveforms, 1) && !holds(&waveforms, 2));
    }
}
