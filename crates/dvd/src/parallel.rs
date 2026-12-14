//! Running independent jobs (transcodes) on several threads.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

/// The most transcodes run at a time; 0: one for every core of the CPU.
static MOST_AT_A_TIME: AtomicUsize = AtomicUsize::new(0);

/// Sets how many transcodes run at a time (Preferences ▸ Memory: each takes memory of its own); 0 runs one for
/// every core of the CPU, as before. M6.1050: no more stretches of a Blu-ray's H.264 are encoded at a time, either.
pub fn set_parallel_transcodes(most: usize) {
    MOST_AT_A_TIME.store(most, Ordering::Relaxed);
    disccraft_transcode::hd::set_encodes_at_a_time(most);
}

/// How many of `jobs` run at a time: one a core, no more than was set, and at least one.
fn workers_for(jobs: usize) -> usize {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let most = match MOST_AT_A_TIME.load(Ordering::Relaxed) {
        0 => cores,
        most => most.min(cores),
    };
    most.min(jobs).max(1)
}

/// What a worker tells the calling thread.
enum Message<R> {
    /// A job's progress: its label and how far it is (0 to 1).
    Progress(String, f32),
    /// Job `index` finished.
    Done(usize, R),
}

/// Runs `work` on `item`, telling `progress` what it reports and, when it is over, that the last step it named is
/// done (M6.497: 1, so a list of the jobs that are running can let it go).
fn run_one<T, R>(
    item: &T,
    progress: &mut dyn FnMut(&str, f32),
    work: &impl Fn(&T, &mut dyn FnMut(&str, f32)) -> R,
) -> R {
    let mut last: Option<String> = None;
    let result = work(item, &mut |label: &str, fraction: f32| {
        if last.as_deref() != Some(label) {
            last = Some(label.to_owned());
        }
        progress(label, fraction);
    });
    if let Some(label) = last {
        progress(&label, 1.0);
    }
    result
}

/// Runs `work` on every item, on as many threads as the CPU has cores (at most one per item), and returns the
/// results in the items' order. `progress` is called on the calling thread with what the jobs report, and with 1 for
/// each job's last step when it is over.
pub(crate) fn run<T: Sync, R: Send>(
    items: &[T],
    progress: &mut dyn FnMut(&str, f32),
    work: impl Fn(&T, &mut dyn FnMut(&str, f32)) -> R + Sync,
) -> Vec<R> {
    let workers = workers_for(items.len());
    if workers <= 1 {
        return items
            .iter()
            .map(|item| run_one(item, progress, &work))
            .collect();
    }
    let next = AtomicUsize::new(0);
    let (sender, receiver) = mpsc::channel::<Message<R>>();
    let mut results: Vec<Option<R>> = items.iter().map(|_| None).collect();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let sender = sender.clone();
            let (next, work) = (&next, &work);
            let _ = scope.spawn(move || {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(index) else {
                        break;
                    };
                    let progress_sender = sender.clone();
                    let mut report = move |label: &str, fraction: f32| {
                        let _ = progress_sender.send(Message::Progress(label.to_owned(), fraction));
                    };
                    let result = run_one(item, &mut report, work);
                    let _ = sender.send(Message::Done(index, result));
                }
            });
        }
        drop(sender);
        for message in receiver {
            match message {
                Message::Progress(label, fraction) => progress(&label, fraction),
                Message::Done(index, result) => {
                    if let Some(slot) = results.get_mut(index) {
                        *slot = Some(result);
                    }
                }
            }
        }
    });
    // Every job sent its result (a worker that panicked takes the scope, and so the build, down with it).
    results.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::run;

    #[test]
    fn results_keep_the_items_order_and_progress_reaches_the_caller() {
        let items: Vec<u64> = (1..=20).collect();
        let mut heard = 0;
        let mut done = Vec::new();
        let results = run(
            &items,
            &mut |label, fraction| {
                heard += 1;
                if fraction >= 1.0 {
                    done.push(label.to_owned());
                }
            },
            |item, report| {
                report(&format!("job {item}"), 0.5);
                // Uneven work, so jobs finish out of order.
                std::thread::sleep(std::time::Duration::from_millis(21 - item));
                item * 10
            },
        );
        assert_eq!(
            results,
            items.iter().map(|item| item * 10).collect::<Vec<_>>()
        );
        // Each job's half way, and (M6.497) its end.
        assert_eq!(heard, 40);
        done.sort();
        let mut expected: Vec<String> = items.iter().map(|item| format!("job {item}")).collect();
        expected.sort();
        assert_eq!(done, expected);
    }
}
