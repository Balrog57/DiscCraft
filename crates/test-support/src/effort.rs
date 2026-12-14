//! What something costs, for tests that nothing hangs or takes far too long (M6.1101).

use std::time::{Duration, Instant};

use cpu_time::ThreadTime;

/// The longest anything may keep a test waiting, whatever it waits for: far more than a busy machine makes of a moment.
pub const LONGEST_WAIT: Duration = Duration::from_secs(120);

/// How much of the processor this thread has had since [`Effort::start`]. A clock on the wall also counts the time other
/// programs and tests had it, and the disk: on a busy machine, a moment's work took longer than any limit that still finds a
/// reader whose time grows with the square of the file.
#[derive(Debug)]
pub struct Effort {
    thread: ThreadTime,
    clock: Instant,
}

impl Effort {
    /// From now on.
    #[must_use]
    pub fn start() -> Self {
        Self {
            thread: ThreadTime::now(),
            clock: Instant::now(),
        }
    }

    /// The processor time of this thread since the start. (What other threads did for it is not in it.)
    #[must_use]
    pub fn spent(&self) -> Duration {
        self.thread.elapsed()
    }

    /// Fails (a test helper) when `what` took more than `most` of the processor, or [`LONGEST_WAIT`] on the clock: work
    /// given to other threads, or waiting for something that does not come.
    #[track_caller]
    pub fn assert_within(&self, most: Duration, what: &str) {
        let (spent, passed) = (self.spent(), self.clock.elapsed());
        assert!(
            spent < most && passed < LONGEST_WAIT,
            "{what} took {spent:?} of the processor, {passed:?} in all"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::Effort;
    use std::time::{Duration, Instant};

    /// M6.1101: the time a thread did not have the processor is not its own; that it had it for is.
    #[test]
    fn only_the_threads_own_work_counts() {
        let effort = Effort::start();
        std::thread::sleep(Duration::from_millis(400));
        effort.assert_within(Duration::from_millis(200), "waiting");
        // (Until the clock of the processor time, which goes on in steps of 16 ms on Windows, has seen it.)
        let start = Instant::now();
        let mut sum = 0_u64;
        while effort.spent() < Duration::from_millis(200) {
            assert!(start.elapsed() < super::LONGEST_WAIT, "{sum}");
            sum = (0..100_000_u64).fold(sum, |sum, n| sum.wrapping_mul(31).wrapping_add(n));
        }
        let over = std::panic::catch_unwind(|| {
            effort.assert_within(Duration::from_millis(200), "working");
        });
        assert!(over.is_err());
    }
}
