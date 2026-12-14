//! M6.1095: pictures are read by threads that do nothing else.
//!
//! Most readers of pictures share their work out (rayon). A thread of a pool that waits for its part of such work takes up
//! any other work of the pool meanwhile, and that may ask for the very picture that the thread is reading: it then waits for
//! a read that only itself can end. Two jobs that wanted one HEIC, a moment apart, never came to their end. So whatever is
//! read while others wait for it (a document of [`crate::doc_cache`], a media source being opened) is read here, and its
//! layers are put together here.

use std::panic::resume_unwind;
use std::sync::OnceLock;
use std::thread::{Builder, scope};

use rayon::ThreadPool;

/// The threads that pictures are read on, as many as the processor runs; `None` when they cannot be started.
fn threads() -> Option<&'static ThreadPool> {
    static THREADS: OnceLock<Option<ThreadPool>> = OnceLock::new();
    THREADS
        .get_or_init(|| {
            rayon::ThreadPoolBuilder::new()
                .thread_name(|index| format!("disccraft-photo-{index}"))
                .build()
                .ok()
        })
        .as_ref()
}

/// What `read` gives. Its work is shared out among threads of its own, and the calling thread takes up nothing else until
/// it is done. (`read` itself waits for no other read.)
pub(crate) fn apart<T: Send>(read: impl FnOnce() -> T + Send) -> T {
    let Some(threads) = threads() else {
        return read();
    };
    // A part of a read, or a thread of no pool, which only waits.
    if threads.current_thread_index().is_some() {
        return read();
    }
    if rayon::current_thread_index().is_none() {
        return threads.install(read);
    }
    // (A pool's thread takes up its pool's work also while it waits for another pool, but not while it waits for a thread.)
    let mut read = Some(read);
    let mut made = None;
    let waited = scope(|scope| {
        Builder::new()
            .name("disccraft-photo".to_owned())
            .spawn_scoped(scope, || {
                made = read.take().map(|read| threads.install(read))
            })
            .map(|thread| thread.join())
    });
    if let Ok(Err(panic)) = waited {
        resume_unwind(panic);
    }
    match (made, read) {
        (Some(made), _) => made,
        // There is no thread to be had.
        (None, Some(read)) => read(),
        (None, None) => resume_unwind(Box::new("a picture was not read")),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::cell::Cell;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    thread_local! {
        static READS: Cell<bool> = const { Cell::new(false) };
    }

    /// How many other jobs the thread of a pool that does `read` takes up meanwhile.
    fn taken_up(read: impl Fn() + Send + Sync) -> usize {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2);
        let pool = Arc::new(pool.build().unwrap());
        let (ended, taken) = (AtomicBool::new(false), AtomicUsize::new(0));
        std::thread::scope(|scope| {
            for _ in 0..3 {
                let _ = scope.spawn(|| {
                    while !ended.load(Ordering::SeqCst) {
                        pool.install(|| {
                            let _ = taken.fetch_add(usize::from(READS.get()), Ordering::SeqCst);
                        });
                        std::thread::sleep(Duration::from_micros(300));
                    }
                });
            }
            pool.install(|| {
                READS.set(true);
                read();
                READS.set(false);
            });
            ended.store(true, Ordering::SeqCst);
        });
        taken.into_inner()
    }

    /// Work in two parts, of which the second takes longer.
    fn shared_out() {
        for _ in 0..20 {
            let part = |length| move || std::thread::sleep(Duration::from_millis(length));
            let _ = rayon::join(part(1), part(4));
        }
    }

    #[test]
    fn a_thread_that_reads_takes_up_nothing_else() {
        assert!(taken_up(shared_out) > 0, "a thread that waits for its part");
        assert_eq!(taken_up(|| super::apart(shared_out)), 0);

        // The pictures of a menu and those of a title, whose readers share their work out.
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
        let dir = disccraft_test_support::TempDir::new("photo-apart").unwrap();
        for name in ["four_colours.heic", "four_colours.avif"] {
            // (A document is read once.)
            let copies: Vec<PathBuf> = (0..10)
                .map(|number| {
                    let path = dir.path().join(format!("{number}-{name}"));
                    std::fs::copy(data.join(name), &path).unwrap();
                    path
                })
                .collect();
            let menu = taken_up(|| {
                for path in &copies {
                    assert!(crate::load_shared(path).is_ok());
                }
            });
            let title = taken_up(|| {
                for path in &copies {
                    assert!(crate::own_still(path).unwrap().read(path).is_ok());
                }
            });
            assert_eq!((menu, title), (0, 0), "{name}");
        }
    }

    /// M6.1106: nor while the layers of a document that is there are put together: the picture of one with a colour profile
    /// is made while others wait for it, as any photo of a title is.
    #[test]
    fn a_thread_that_puts_layers_together_takes_up_nothing_else() {
        const SIZE: (u32, u32) = (3_000, 2_000);
        let dir = disccraft_test_support::TempDir::new("photo-layers-apart").unwrap();
        let path = dir.path().join("layers.psd");
        let layer = |shade| crate::PsdLayer::Raster {
            name: format!("Layer {shade}"),
            visible: true,
            rgba: vec![shade; 3_000 * 2_000 * 4],
        };
        crate::write_layered_psd(&path, SIZE.0, SIZE.1, &[layer(90), layer(120)]).unwrap();
        let _ = crate::load_shared(&path).unwrap();
        let taken = taken_up(|| {
            for _ in 0..5 {
                let picture = crate::load_image(&path).unwrap();
                assert_eq!((picture.width, picture.height), SIZE);
            }
        });
        assert_eq!(taken, 0);
    }
}
